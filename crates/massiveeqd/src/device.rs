use anyhow::{Context, Result};
use massiveeq_core::{DeviceInfo, DeviceKey, Library, RememberedDevice};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphSettings {
    pub sample_rate: u32,
    pub quantum: u32,
}

// The discovery snapshot already contains settings metadata. Refresh this
// copy on each registry pulse, not for each edit in between pulses.
static GRAPH: std::sync::Mutex<Option<GraphSettings>> = std::sync::Mutex::new(None);
pub async fn graph_settings() -> GraphSettings {
    if let Some(graph) = *GRAPH.lock().unwrap() {
        return graph;
    }
    let output = Command::new("pw-metadata")
        .args(["-n", "settings", "0"])
        .output()
        .await;
    let text = output
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default();
    GraphSettings {
        sample_rate: metadata_number(&text, "clock.rate").unwrap_or(48_000),
        // Capacity must cover a runtime quantum increase without allocating in
        // the audio callback. Recompilation later reduces this after a graph
        // setting change is observed.
        quantum: metadata_number(&text, "clock.max-quantum")
            .or_else(|| metadata_number(&text, "clock.quantum"))
            .unwrap_or(2_048),
    }
}

/// Settings for a device that runs at `rate` instead of the default rate.
/// PipeWire scales its quantum limits with the rate, so a 96 kHz cycle can
/// be twice as long as the largest 48 kHz one.
pub fn settings_at_rate(graph: GraphSettings, rate: u32) -> GraphSettings {
    let scaled = (graph.quantum as u64 * rate as u64).div_ceil(graph.sample_rate.max(1) as u64);
    GraphSettings {
        sample_rate: rate,
        quantum: graph.quantum.max(scaled.min(u32::MAX as u64) as u32),
    }
}

/// The rate PipeWire's graph runs at, the rates it may switch to, and the
/// rates of the audio playing into it, to tell native playback from resampled.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct GraphInfo {
    pub rate: Option<u32>,
    pub quantum: Option<u32>,
    pub allowed_rates: Vec<u32>,
    pub streams: Vec<StreamRate>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StreamRate {
    pub name: String,
    pub rate: u32,
}

fn metadata_settings(objects: &[Value]) -> Option<GraphSettings> {
    let entries = objects
        .iter()
        .find(|obj| {
            obj.pointer("/props/metadata.name")
                .is_some_and(|v| v == "settings")
        })?
        .get("metadata")?
        .as_array()?;
    let value = |key: &str| {
        let v = entries.iter().find(|e| e["key"] == key)?.get("value")?;
        v.as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .or_else(|| v.as_str()?.parse().ok())
            .filter(|v| *v > 0)
    };
    Some(GraphSettings {
        sample_rate: value("clock.rate")?,
        quantum: value("clock.max-quantum").or_else(|| value("clock.quantum"))?,
    })
}

pub fn graph_info(objects: &[Value]) -> GraphInfo {
    let settings = objects
        .iter()
        .filter(|object| {
            object.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Metadata")
                && object
                    .pointer("/props/metadata.name")
                    .and_then(Value::as_str)
                    == Some("settings")
        })
        .filter_map(|object| object.get("metadata").and_then(Value::as_array))
        .flatten()
        .collect::<Vec<_>>();
    let setting = |key: &str| {
        settings
            .iter()
            .find(|entry| entry.get("key").and_then(Value::as_str) == Some(key))
            .and_then(|entry| entry.get("value"))
    };
    let number = |value: &Value| {
        value
            .as_u64()
            .or_else(|| value.as_str()?.trim().parse().ok())
            .map(|value| value as u32)
    };
    let forced = setting("clock.force-rate")
        .and_then(number)
        .filter(|rate| *rate > 0);
    let allowed_rates = match setting("clock.allowed-rates") {
        Some(Value::Array(values)) => values.iter().filter_map(number).collect(),
        Some(Value::String(text)) => text
            .trim_matches(|c| c == '[' || c == ']')
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter_map(|value| value.parse().ok())
            .collect(),
        _ => Vec::new(),
    };
    let streams = objects
        .iter()
        .filter(|object| {
            object.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Node")
                && object.pointer("/info/state").and_then(Value::as_str) == Some("running")
        })
        .filter_map(|object| {
            let props = object.pointer("/info/props")?.as_object()?;
            if string(props, "media.class") != Some("Stream/Output/Audio")
                || string(props, "node.name").is_some_and(|name| name.starts_with("massiveeq."))
            {
                return None;
            }
            let rate = object
                .pointer("/info/params/Format/0/rate")
                .and_then(Value::as_u64)? as u32;
            let name = string(props, "application.name")
                .or_else(|| string(props, "media.name"))
                .or_else(|| string(props, "node.name"))
                .unwrap_or("Audio")
                .to_owned();
            Some(StreamRate { name, rate })
        })
        .collect();
    // clock.rate is only the default: PipeWire may run an output at another
    // allowed rate to play the music natively, as its sink's format shows.
    let running = objects
        .iter()
        .filter(|object| {
            object.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Node")
                && object.pointer("/info/state").and_then(Value::as_str) == Some("running")
                && object
                    .pointer("/info/props/media.class")
                    .and_then(Value::as_str)
                    == Some("Audio/Sink")
                && !object
                    .pointer("/info/props/node.name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| name.starts_with("massiveeq."))
        })
        .find_map(|object| object.pointer("/info/params/Format/0/rate")?.as_u64())
        .map(|rate| rate as u32);
    let forced_quantum = setting("clock.force-quantum")
        .and_then(number)
        .filter(|quantum| *quantum > 0);
    let quantum = forced_quantum.or_else(|| {
        setting("clock.quantum")
            .and_then(number)
            .filter(|quantum| *quantum > 0)
    });
    GraphInfo {
        rate: forced
            .or(running)
            .or_else(|| setting("clock.rate").and_then(number)),
        quantum,
        allowed_rates,
        streams,
    }
}

pub async fn discover(library: &mut Library) -> Result<(Vec<DeviceInfo>, GraphInfo)> {
    let objects = registry().await?;
    *GRAPH.lock().unwrap() = metadata_settings(&objects);
    Ok(devices_from_dump(&objects, library))
}

pub async fn registry() -> Result<Vec<Value>> {
    let output = Command::new("pw-dump")
        .output()
        .await
        .context("could not run pw-dump")?;
    if !output.status.success() {
        anyhow::bail!("pw-dump exited with {}", output.status);
    }
    let objects: Vec<Value> =
        serde_json::from_slice(&output.stdout).context("invalid pw-dump JSON")?;
    Ok(objects)
}

/// Outputs and graph settings from a pw-dump, with the library's
/// assignments, and remembered outputs that are not connected.
fn devices_from_dump(objects: &[Value], library: &mut Library) -> (Vec<DeviceInfo>, GraphInfo) {
    let default_sink = default_sink_name(objects);
    let graph = graph_info(objects);
    let cards = card_props(objects);
    let sinks_per_card = sinks_per_card(objects);
    let mut devices = Vec::new();
    let mut renamed_keys = Vec::new();
    for object in objects {
        if object.get("type").and_then(Value::as_str) != Some("PipeWire:Interface:Node") {
            continue;
        }
        let Some(props) = object.pointer("/info/props").and_then(Value::as_object) else {
            continue;
        };
        if string(props, "media.class") != Some("Audio/Sink") {
            continue;
        }
        let node_name = string(props, "node.name").unwrap_or_default().to_owned();
        // PipeWire's placeholder when there is no real output.
        if node_name.starts_with("massiveeq.") || node_name == "auto_null" {
            continue;
        }
        let card = string(props, "device.id")
            .map(str::to_owned)
            .or_else(|| integer(props, "device.id").map(|id| id.to_string()))
            .and_then(|id| cards.get(&id));
        let backend = string(props, "device.api").unwrap_or("unknown").to_owned();
        let (stable_id, route) = if backend == "bluez5" {
            (
                string(props, "api.bluez5.address")
                    .or_else(|| string(props, "device.string"))
                    .unwrap_or(&node_name)
                    .to_owned(),
                string(props, "api.bluez5.profile")
                    .unwrap_or("playback")
                    .to_owned(),
            )
        } else {
            (
                card_stable_id(card)
                    .or_else(|| legacy_stable_id(props))
                    .unwrap_or(&node_name)
                    .to_owned(),
                string(props, "device.profile.name")
                    .or_else(|| string(props, "api.alsa.path"))
                    .unwrap_or("playback")
                    .to_owned(),
            )
        };
        let key = DeviceKey {
            backend,
            stable_id,
            route,
        };
        let storage_key = key.as_storage_key();
        // Earlier versions keyed cards by `object.path`, which holds the ALSA
        // card number and changes between plug-ins; carry those settings over.
        if key.backend != "bluez5"
            && let Some(old_id) = legacy_stable_id(props).or(Some(node_name.as_str()))
            && old_id != key.stable_id
        {
            let old_key = DeviceKey {
                stable_id: old_id.to_owned(),
                ..key.clone()
            }
            .as_storage_key();
            renamed_keys.push((old_key, storage_key.clone()));
            // The same card seen earlier under other card numbers: same name
            // and route, keyed by an ALSA path.
            let node_description = string(props, "node.description").unwrap_or_default();
            renamed_keys.extend(
                library
                    .remembered_devices
                    .iter()
                    .filter(|(_, remembered)| {
                        remembered.key.backend == key.backend
                            && remembered.key.route == key.route
                            && remembered.key.stable_id.starts_with("alsa:")
                            && !node_description.is_empty()
                            && remembered.description == node_description
                    })
                    .map(|(old_key, _)| (old_key.clone(), storage_key.clone())),
            );
        }
        let channels = integer(props, "audio.channels")
            .unwrap_or_else(|| channel_count(string(props, "audio.position")))
            as u32;
        // A surround MassiveEQ sink stands in for its device as the system output.
        let is_default = default_sink.as_deref().is_some_and(|default| {
            default == node_name || default == crate::native_filter::node_name_for(&storage_key)
        });
        devices.push(DeviceInfo {
            key,
            node_name,
            description: output_name(props, card, &sinks_per_card),
            channels: channels.max(1),
            connected: true,
            assigned_profile: library.assignments.get(&storage_key).cloned(),
            bypassed: library.bypassed_devices.contains(&storage_key),
            is_default,
        });
    }
    for (old_key, new_key) in renamed_keys {
        migrate_device_key(library, &old_key, &new_key);
    }
    // Remembered entries from the card-number keys that nothing refers to.
    library
        .remembered_devices
        .retain(|storage_key, remembered| {
            library.assignments.contains_key(storage_key)
                || library.bypassed_devices.contains(storage_key)
                || !(remembered.key.stable_id.starts_with("alsa:")
                    || remembered.key.stable_id == "auto_null")
        });
    for device in &mut devices {
        let storage_key = device.key.as_storage_key();
        device.assigned_profile = library.assignments.get(&storage_key).cloned();
        device.bypassed = library.bypassed_devices.contains(&storage_key);
    }
    let connected_keys = devices
        .iter()
        .map(|device| device.key.as_storage_key())
        .collect::<std::collections::HashSet<_>>();
    for device in &devices {
        library
            .remembered_devices
            .insert(device.key.as_storage_key(), RememberedDevice::from(device));
    }
    let legacy_keys = library
        .assignments
        .keys()
        .chain(library.bypassed_devices.iter())
        .filter(|key| !library.remembered_devices.contains_key(*key))
        .cloned()
        .collect::<Vec<_>>();
    for storage_key in legacy_keys {
        if let Some(remembered) = remembered_from_storage_key(&storage_key) {
            library.remembered_devices.insert(storage_key, remembered);
        }
    }
    devices.extend(
        library
            .remembered_devices
            .iter()
            .filter(|(key, _)| !connected_keys.contains(*key))
            .map(|(storage_key, remembered)| DeviceInfo {
                key: remembered.key.clone(),
                node_name: remembered.node_name.clone(),
                description: remembered_name(remembered),
                channels: remembered.channels,
                connected: false,
                assigned_profile: library.assignments.get(storage_key).cloned(),
                bypassed: library.bypassed_devices.contains(storage_key),
                is_default: false,
            }),
    );
    devices.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| a.description.cmp(&b.description))
    });
    (devices, graph)
}

/// Properties of each PipeWire device (sound card), by object id.
fn card_props(objects: &[Value]) -> HashMap<String, Map<String, Value>> {
    objects
        .iter()
        .filter(|object| {
            object.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Device")
        })
        .filter_map(|object| {
            let id = object.get("id")?.as_u64()?.to_string();
            let props = object.pointer("/info/props")?.as_object()?.clone();
            Some((id, props))
        })
        .collect()
}

/// How many sinks each card has, so names only carry the profile when a card
/// has several outputs (HDMI ports, for example).
fn sinks_per_card(objects: &[Value]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for props in objects
        .iter()
        .filter_map(|object| object.pointer("/info/props").and_then(Value::as_object))
        .filter(|props| string(props, "media.class") == Some("Audio/Sink"))
    {
        if let Some(id) = props
            .get("device.id")
            .map(|id| id.to_string().trim_matches('"').to_owned())
        {
            *counts.entry(id).or_insert(0) += 1;
        }
    }
    counts
}

/// A card's identity that survives replugging and reboots: the USB serial,
/// else where it sits on the bus, else PipeWire's device name.
fn card_stable_id(card: Option<&Map<String, Value>>) -> Option<&str> {
    let card = card?;
    string(card, "device.serial")
        .or_else(|| string(card, "device.bus-path"))
        .or_else(|| string(card, "device.name"))
}

/// How MassiveEQ 1.0 identified a card, from the node alone.
fn legacy_stable_id(props: &Map<String, Value>) -> Option<&str> {
    string(props, "device.serial")
        .or_else(|| string(props, "device.bus-path"))
        .or_else(|| string(props, "object.path"))
}

/// The card's own name ("USB-C to 3.5mm Headphone Jack Adapter") rather than
/// the node's, which ends in the profile ("… Analog Stereo"). Cards with
/// several outputs keep the node name so they stay apart. Bluetooth call mode
/// is named, since it is a separate output from the music one.
fn output_name(
    props: &Map<String, Value>,
    card: Option<&Map<String, Value>>,
    sinks_per_card: &HashMap<String, usize>,
) -> String {
    let node = string(props, "node.description")
        .or_else(|| string(props, "media.name"))
        .unwrap_or("Audio output");
    let card_id = props
        .get("device.id")
        .map(|id| id.to_string().trim_matches('"').to_owned());
    let single = card_id
        .and_then(|id| sinks_per_card.get(&id))
        .is_none_or(|count| *count <= 1);
    let name = card
        .and_then(|card| string(card, "device.description"))
        .filter(|_| single)
        .unwrap_or(node);
    let call_mode = string(props, "device.api") == Some("bluez5")
        && string(props, "api.bluez5.profile").is_some_and(is_call_mode);
    if call_mode {
        format!("{name} (call mode)")
    } else {
        name.to_owned()
    }
}

fn is_call_mode(route: &str) -> bool {
    route.contains("headset") || route.contains("hfp") || route.contains("hsp")
}

/// A remembered output's name; Bluetooth call mode saved before it was named
/// gets the label too.
fn remembered_name(remembered: &RememberedDevice) -> String {
    if remembered.key.backend == "bluez5"
        && is_call_mode(&remembered.key.route)
        && !remembered.description.ends_with("(call mode)")
    {
        format!("{} (call mode)", remembered.description)
    } else {
        remembered.description.clone()
    }
}

/// Move a card's assignment, bypass and memory from an old key to its new one,
/// unless the new key already has its own.
fn migrate_device_key(library: &mut Library, old_key: &str, new_key: &str) {
    let new_has_settings =
        library.assignments.contains_key(new_key) || library.bypassed_devices.contains(new_key);
    let profile = library.assignments.remove(old_key);
    let bypassed = library.bypassed_devices.remove(old_key);
    library.remembered_devices.remove(old_key);
    if new_has_settings {
        return;
    }
    if let Some(profile) = profile {
        library.assignments.insert(new_key.to_owned(), profile);
    }
    if bypassed {
        library.bypassed_devices.insert(new_key.to_owned());
    }
}

/// Node name of `default.audio.sink` from the `default` metadata object in a pw-dump.
pub fn default_sink_name(objects: &[Value]) -> Option<String> {
    objects
        .iter()
        .filter(|object| {
            object.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Metadata")
                && object
                    .pointer("/props/metadata.name")
                    .and_then(Value::as_str)
                    == Some("default")
        })
        .filter_map(|object| object.get("metadata").and_then(Value::as_array))
        .flatten()
        .find(|entry| entry.get("key").and_then(Value::as_str) == Some("default.audio.sink"))
        .and_then(|entry| entry.pointer("/value/name"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn remembered_from_storage_key(storage_key: &str) -> Option<RememberedDevice> {
    let mut parts = storage_key.splitn(3, '|');
    let backend = parts.next()?.to_owned();
    let stable_id = parts.next()?.to_owned();
    let route = parts.next()?.to_owned();
    if backend.is_empty() || stable_id.is_empty() || route.is_empty() {
        return None;
    }
    let description = if backend == "bluez5" {
        format!("Previously used Bluetooth output · {stable_id}")
    } else {
        format!("Previously used audio output · {stable_id}")
    };
    Some(RememberedDevice {
        key: DeviceKey {
            backend,
            stable_id,
            route,
        },
        node_name: String::new(),
        description,
        channels: 2,
    })
}

fn string<'a>(props: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    props.get(key).and_then(Value::as_str)
}
fn integer(props: &Map<String, Value>, key: &str) -> Option<u64> {
    props
        .get(key)
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
}
/// Channels in an `audio.position` list. PipeWire writes `[ FL FR ]`, while
/// EasyEffects and other clients write `FL,FR`.
fn channel_count(position: Option<&str>) -> u64 {
    position
        .map(|value| {
            value
                .split(|c: char| c == ',' || c == '[' || c == ']' || c.is_whitespace())
                .filter(|name| !name.is_empty())
                .count() as u64
        })
        .filter(|v| *v > 0)
        .unwrap_or(2)
}

fn metadata_number(text: &str, key: &str) -> Option<u32> {
    text.lines().find_map(|line| {
        line.contains(&format!("key:'{key}'"))
            .then(|| {
                line.split("value:'")
                    .nth(1)?
                    .split('\'')
                    .next()?
                    .trim()
                    .parse()
                    .ok()
            })
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_graph_settings_metadata() {
        let text = "update: id:0 key:'clock.rate' value:'96000' type:''\nupdate: id:0 key:'clock.max-quantum' value:'4096' type:''";
        assert_eq!(metadata_number(text, "clock.rate"), Some(96_000));
        assert_eq!(metadata_number(text, "clock.max-quantum"), Some(4_096));
    }

    #[test]
    fn reads_graph_and_stream_rates_from_pw_dump() {
        let objects: Vec<Value> = serde_json::from_str(
            r#"[
              {"type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "settings"},
               "metadata": [
                 {"key": "clock.rate", "value": 48000},
                 {"key": "clock.quantum", "value": 1024},
                 {"key": "clock.force-quantum", "value": 0},
                 {"key": "clock.allowed-rates", "value": "[ 44100 48000 ]"},
                 {"key": "clock.force-rate", "value": 0}
               ]},
              {"type": "PipeWire:Interface:Node", "info": {"state": "running",
               "props": {"media.class": "Stream/Output/Audio", "application.name": "mpv"},
               "params": {"Format": [{"rate": 44100}]}}},
              {"type": "PipeWire:Interface:Node", "info": {"state": "idle",
               "props": {"media.class": "Stream/Output/Audio", "application.name": "Firefox"},
               "params": {"Format": [{"rate": 48000}]}}},
              {"type": "PipeWire:Interface:Node", "info": {"state": "running",
               "props": {"media.class": "Stream/Output/Audio", "node.name": "massiveeq.output.1"},
               "params": {"Format": [{"rate": 48000}]}}}
            ]"#,
        )
        .unwrap();
        assert_eq!(
            graph_info(&objects),
            GraphInfo {
                rate: Some(48_000),
                quantum: Some(1_024),
                allowed_rates: vec![44_100, 48_000],
                streams: vec![StreamRate {
                    name: "mpv".into(),
                    rate: 44_100
                }],
            }
        );

        // The DAC switched to 44.1 kHz for mpv: that is the graph's rate now.
        let mut switched = objects.clone();
        switched.push(
            serde_json::json!({"type": "PipeWire:Interface:Node", "info": {
            "state": "running",
            "props": {"media.class": "Audio/Sink", "node.name": "alsa_output.usb"},
            "params": {"Format": [{"rate": 44100}]}}}),
        );
        switched.push(
            serde_json::json!({"type": "PipeWire:Interface:Node", "info": {
            "state": "running",
            "props": {"media.class": "Audio/Sink", "node.name": "massiveeq.1"},
            "params": {"Format": [{"rate": 48000}]}}}),
        );
        assert_eq!(graph_info(&switched).rate, Some(44_100));
    }

    #[test]
    fn quantum_capacity_grows_with_the_rate() {
        let graph = GraphSettings {
            sample_rate: 48_000,
            quantum: 2_048,
        };
        assert_eq!(settings_at_rate(graph, 96_000).quantum, 4_096);
        assert_eq!(settings_at_rate(graph, 192_000).quantum, 8_192);
        assert_eq!(settings_at_rate(graph, 44_100).quantum, 2_048);
        assert_eq!(settings_at_rate(graph, 88_200).quantum, 3_764);
        assert_eq!(settings_at_rate(graph, 48_000), graph);
    }

    #[test]
    fn counts_positions_in_either_list_style() {
        assert_eq!(channel_count(Some("[ FL FR ]")), 2);
        assert_eq!(channel_count(Some("FL,FR")), 2);
        assert_eq!(channel_count(Some("FL, FR, FC, LFE")), 4);
        assert_eq!(channel_count(Some("MONO")), 1);
        assert_eq!(channel_count(Some("[]")), 2);
        assert_eq!(channel_count(None), 2);
    }

    #[test]
    fn finds_default_sink_in_pw_dump() {
        let objects: Vec<Value> = serde_json::from_str(
            r#"[
              {"type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "settings"},
               "metadata": [{"key": "clock.rate", "value": 48000}]},
              {"type": "PipeWire:Interface:Metadata", "props": {"metadata.name": "default"},
               "metadata": [
                 {"key": "default.configured.audio.sink", "value": {"name": "old"}},
                 {"key": "default.audio.sink", "value": {"name": "bluez_output.AA_BB.1"}}
               ]}
            ]"#,
        )
        .unwrap();
        assert_eq!(
            default_sink_name(&objects).as_deref(),
            Some("bluez_output.AA_BB.1")
        );
        assert_eq!(default_sink_name(&objects[..1]), None);
    }

    fn card_dump(card_number: u32) -> Vec<Value> {
        serde_json::json!([
            {"id": 40, "type": "PipeWire:Interface:Device", "info": {"props": {
                "device.name": "alsa_card.usb-Example_DAC_1234-00",
                "device.description": "Example DAC",
                "device.serial": "Example_DAC_1234",
                "device.bus-path": "pci-0000:c3:00.4-usb-0:1:2.0"}}},
            {"id": 41, "type": "PipeWire:Interface:Node", "info": {"props": {
                "media.class": "Audio/Sink", "device.api": "alsa", "device.id": 40,
                "node.name": "alsa_output.usb-Example_DAC_1234-00.analog-stereo",
                "node.description": "Example DAC Analog Stereo",
                "object.path": format!("alsa:acp:DAC:{card_number}:playback"),
                "device.profile.name": "analog-stereo", "audio.channels": 2}}},
            {"id": 50, "type": "PipeWire:Interface:Device", "info": {"props": {
                "device.name": "bluez_card.6C_12_70_00_00_01", "device.description": "Buds"}}},
            {"id": 51, "type": "PipeWire:Interface:Node", "info": {"props": {
                "media.class": "Audio/Sink", "device.api": "bluez5", "device.id": 50,
                "node.name": "bluez_output.6C_12_70_00_00_01.1", "node.description": "Buds",
                "api.bluez5.address": "6C:12:70:00:00:01", "api.bluez5.profile": "headset-head-unit",
                "audio.channels": 1}}},
            {"id": 60, "type": "PipeWire:Interface:Node", "info": {"props": {
                "media.class": "Audio/Sink", "node.name": "auto_null",
                "node.description": "Dummy Output"}}}
        ])
        .as_array()
        .unwrap()
        .clone()
    }

    #[test]
    fn keys_cards_by_serial_and_keeps_settings_from_card_number_keys() {
        let mut library = Library::default();
        let old_key = "alsa|alsa:acp:DAC:1:playback|analog-stereo";
        library.assignments.insert(old_key.into(), "profile".into());
        library.bypassed_devices.insert(old_key.into());
        // A stale entry from another card number, with nothing assigned.
        let stale = "alsa|alsa:acp:DAC:3:playback|analog-stereo";
        library
            .remembered_devices
            .insert(stale.into(), remembered_from_storage_key(stale).unwrap());

        let (devices, _) = devices_from_dump(&card_dump(1), &mut library);
        let names: Vec<_> = devices.iter().map(|d| d.description.as_str()).collect();
        assert_eq!(names, ["Buds (call mode)", "Example DAC"]);
        let dac = devices
            .iter()
            .find(|d| d.description == "Example DAC")
            .unwrap();
        assert_eq!(dac.key.stable_id, "Example_DAC_1234");
        assert_eq!(dac.assigned_profile.as_deref(), Some("profile"));
        assert!(dac.bypassed);
        assert!(!library.assignments.contains_key(old_key));
        assert!(!library.remembered_devices.contains_key(stale));

        // Replugged as another card number: same key, same settings.
        // A second legacy entry for the same card, remembered under card 2
        // with its own profile, merges in rather than staying a duplicate.
        let other = "alsa|alsa:acp:DAC:2:playback|analog-stereo";
        library.assignments.insert(other.into(), "older".into());
        let mut remembered = remembered_from_storage_key(other).unwrap();
        remembered.description = "Example DAC Analog Stereo".into();
        library.remembered_devices.insert(other.into(), remembered);
        let (devices, _) = devices_from_dump(&card_dump(3), &mut library);
        let dac = devices
            .iter()
            .find(|d| d.description == "Example DAC")
            .unwrap();
        assert_eq!(dac.key.stable_id, "Example_DAC_1234");
        assert_eq!(dac.assigned_profile.as_deref(), Some("profile"));
        assert_eq!(devices.len(), 2);
        assert!(!library.assignments.contains_key(other));
        assert!(!library.remembered_devices.contains_key(other));
    }

    #[test]
    fn preserves_legacy_bluetooth_assignment_as_a_remembered_output() {
        let remembered = remembered_from_storage_key("bluez5|6C:12:70:4B:F7:C9|a2dp-sink").unwrap();
        assert_eq!(remembered.key.backend, "bluez5");
        assert_eq!(remembered.key.route, "a2dp-sink");
        assert!(remembered.description.contains("Bluetooth"));
        let call =
            remembered_from_storage_key("bluez5|6C:12:70:4B:F7:C9|headset-head-unit").unwrap();
        assert!(remembered_name(&call).ends_with("(call mode)"));
        assert!(!remembered_name(&remembered).ends_with("(call mode)"));
    }
}
