use crate::{device, native_filter::NativeFilter};
use anyhow::{Context, Result};
use massiveeq_core::{COMPARISON_BYPASS_ID, ComparisonSet, DeviceInfo, Library, Storage};
use massiveeq_dsp::{
    CompileOptions, CompiledProfile, DspVolume, ProfileProcessor, attenuate_for_comparison,
    compile_bypass_with_gain, compile_profile, hold_output_gain, perceived_output_level_db,
    widen_input,
};
use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::Arc;
use tokio::{
    process::Command,
    time::{Duration, sleep},
};

pub struct FilterHost {
    filters: HashMap<String, ActiveFilter>,
    errors: HashMap<String, String>,
    /// Wakes the service when a sink's device switches rate.
    rate_changed: Option<tokio::sync::mpsc::Sender<()>>,
}

struct ActiveFilter {
    filter: NativeFilter,
    revision: u64,
    sample_rate: u32,
    quantum: u32,
    latency_frames: u32,
    /// Channels the sink takes in; more than the device's for a surround sink.
    input_channels: u32,
    /// The sink is a visible output that may stand in as the system
    /// default: a 7.1 sink, or one whose volume MassiveEQ applies.
    visible: bool,
    volume_in_dsp: bool,
    /// The physical output's node, which takes the volume back when a DSP
    /// volume sink goes away.
    device_node_name: String,
    // Retain the original level across partial command or routing failures.
    handoff_ceiling: Option<f64>,
}

impl FilterHost {
    pub async fn new() -> Result<Self> {
        Ok(Self {
            filters: HashMap::new(),
            errors: HashMap::new(),
            rate_changed: None,
        })
    }

    /// Ask for a reconcile whenever an output starts running at a new rate.
    pub fn notify_rate_changes(&mut self, events: tokio::sync::mpsc::Sender<()>) {
        self.rate_changed = Some(events);
    }

    /// Stop every sink. Outputs whose volume was in the DSP get it back on
    /// the device, so nothing is louder while MassiveEQ is away; returns the
    /// device volumes to raise them back to when MassiveEQ returns.
    pub async fn stop_all(&mut self) -> Vec<(String, f64)> {
        let mut ceilings = Vec::new();
        for (key, mut active) in self.filters.drain() {
            if active.filter.volume.is_some() {
                // A transient registry failure must not immediately retire the sink.
                for attempt in 0..3 {
                    if let Some(ceiling) = hand_back_volume(&mut active).await {
                        ceilings.push((key.clone(), ceiling));
                        break;
                    }
                    if attempt == 2 {
                        eprintln!("massiveeqd: could not verify volume handoff for {key}");
                    } else {
                        sleep(Duration::from_millis(100)).await;
                    }
                }
            }
            active.filter.stop();
        }
        ceilings
    }

    pub async fn reconcile(
        &mut self,
        storage: &Storage,
        library: &Library,
        devices: &[DeviceInfo],
        force_update: bool,
        edits: &crate::live_edit::Sessions,
    ) -> Result<()> {
        let finished = self
            .filters
            .iter()
            .filter(|(_, active)| active.filter.is_finished())
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        for key in finished {
            if let Some(active) = self.filters.remove(&key) {
                active.filter.stop();
            }
        }

        let desired = devices
            .iter()
            .filter(|device| {
                device.connected
                    && matches!(device.channels, 1 | 2)
                    && device_has_runtime_profile(library, &device.key.as_storage_key())
            })
            .map(|device| device.key.as_storage_key())
            .collect::<HashSet<_>>();
        let stale = self
            .filters
            .keys()
            .filter(|key| !desired.contains(*key))
            .cloned()
            .collect::<Vec<_>>();
        for key in stale {
            if let Some(mut active) = self.filters.remove(&key) {
                if active.visible
                    && let Some(device) = devices
                        .iter()
                        .find(|device| device.connected && device.key.as_storage_key() == key)
                    && let Err(error) = release_sink(&mut active, &device.node_name, true).await
                {
                    self.filters.insert(key.clone(), active);
                    self.errors.insert(key, error.to_string());
                    continue;
                }
                active.filter.stop();
            }
            self.errors.remove(&key);
        }

        let graph = device::graph_settings().await;
        for device in devices {
            let key = device.key.as_storage_key();
            if !desired.contains(&key) {
                continue;
            }
            let volume_in_dsp = library.volume.get(&key).is_some_and(|volume| volume.in_dsp);
            // PipeWire may run this output at another rate than the default,
            // to play the music natively; its chain must be built for that.
            let mut settings = graph;
            if let Some(rate) = self
                .filters
                .get(&key)
                .and_then(|active| active.filter.stream_rate())
            {
                settings = device::settings_at_rate(graph, rate);
            }
            let revision = match playback_revision(storage, library, device, settings, edits) {
                Ok(v) => v,
                Err(e) => {
                    self.errors.insert(key, e.to_string());
                    continue;
                }
            };
            if !force_update
                && self.filters.get(&key).is_some_and(|active| {
                    active.filter.volume.as_ref().is_none_or(|v| v.armed())
                        && active.revision == revision
                        && active.sample_rate == settings.sample_rate
                        && active.quantum == settings.quantum
                        && active.volume_in_dsp == volume_in_dsp
                })
            {
                if let Some(active) = self.filters.get_mut(&key) {
                    active.filter.reap();
                }
                continue;
            }

            let (compiled, _) =
                match compile_output_with_edits(storage, library, device, settings, edits) {
                    Ok(value) => value,
                    Err(error) => {
                        self.errors.insert(key.clone(), error.to_string());
                        // The engine holds silence at a mismatched rate.
                        continue;
                    }
                };
            let latency_frames = compiled.latency_frames;
            let processor = match ProfileProcessor::new(&compiled) {
                Ok(processor) => Box::new(processor),
                Err(error) => {
                    self.errors.insert(key, error.to_string());
                    continue;
                }
            };

            let input_channels = compiled.input_channels;
            let surround = input_channels > device.channels;
            // The sink follows the device's rate by itself, so a rate change
            // only needs a new chain, unless the latency it reports changes.
            if let Some(active) = self.filters.get_mut(&key)
                && active.filter.volume.as_ref().is_none_or(|v| v.armed())
                && same_latency(
                    (active.latency_frames, active.sample_rate),
                    (latency_frames, settings.sample_rate),
                )
                && active.input_channels == input_channels
                && active.volume_in_dsp == volume_in_dsp
            {
                match active.filter.update(processor) {
                    Ok(()) => {
                        active.revision = revision;
                        active.sample_rate = settings.sample_rate;
                        active.quantum = settings.quantum;
                        active.latency_frames = latency_frames;
                        self.errors.remove(&key);
                    }
                    Err(error) => {
                        self.errors.insert(key, error.to_string());
                    }
                }
                continue;
            }

            // Rate, capacity and reported latency are PipeWire node properties.
            // Start the verified replacement before retiring the old endpoint.
            // A visible sink's volume belongs to the user: a fresh node starts
            // at 100%, so put the volume back on it.
            let surround_volumes = node_volumes(self.surround_node_names()).await;
            let visible = surround || volume_in_dsp;
            // Only this sink's mute is in reach of the mute key once it stands
            // in for the device, so a muted device's mute moves onto it.
            let device_muted = volume_in_dsp
                && node_volume(&device.node_name)
                    .await
                    .is_some_and(|volume| volume.muted);
            let dsp_volume = volume_in_dsp.then(|| {
                let level = self
                    .filters
                    .get(&key)
                    .and_then(|active| active.filter.volume.as_ref())
                    .map(|volume| volume.level())
                    .or_else(|| library.volume.get(&key).map(|volume| volume.level))
                    .unwrap_or(1.0);
                let volume = Arc::new(DspVolume::new(input_channels as usize, level));
                volume.set_muted(
                    self.filters
                        .get(&key)
                        .and_then(|a| a.filter.volume.as_ref())
                        .map_or_else(
                            || library.volume.get(&key).is_some_and(|v| v.muted),
                            |v| v.muted(),
                        )
                        || device_muted,
                );
                volume
            });
            let replacement = match NativeFilter::spawn(
                device.clone(),
                processor,
                settings.sample_rate,
                settings.quantum,
                latency_frames,
                self.rate_changed.clone(),
                dsp_volume.clone(),
            ) {
                Ok(filter) => filter,
                Err(error) => {
                    self.errors.insert(key, error.to_string());
                    continue;
                }
            };
            if let Some(mut old) = self.filters.remove(&key) {
                if !volume_in_dsp
                    && old.visible
                    && let Err(error) = release_sink(&mut old, &device.node_name, !visible).await
                {
                    replacement.stop();
                    self.filters.insert(key.clone(), old);
                    self.errors.insert(key, error.to_string());
                    continue;
                }
                old.filter.stop();
            }
            self.filters.insert(
                key.clone(),
                ActiveFilter {
                    filter: replacement,
                    revision,
                    sample_rate: settings.sample_rate,
                    quantum: settings.quantum,
                    latency_frames,
                    input_channels,
                    visible,
                    volume_in_dsp,
                    device_node_name: device.node_name.clone(),
                    handoff_ceiling: None,
                },
            );
            self.errors.remove(&key);
            let visible_names = self
                .filters
                .values()
                .filter(|active| active.visible)
                .map(|active| active.filter.node_name.clone())
                .collect::<Vec<_>>();
            let _ = normalize_virtual_nodes(&visible_names).await;
            for (name, volume) in &surround_volumes {
                if self.filters.values().any(|active| {
                    active.visible && !active.volume_in_dsp && &active.filter.node_name == name
                }) {
                    let _ = set_node_volume(name, volume).await;
                }
            }
            let node_name = self.filters[&key].filter.node_name.clone();
            if let Some(volume) = &dsp_volume {
                // Show the saved level on the new sink, then take changes.
                if let Err(error) = set_node_volume(
                    &node_name,
                    &NodeVolume {
                        volume: format!("{:.4}", volume.level()),
                        muted: volume.muted(),
                    },
                )
                .await
                {
                    self.errors.insert(key, error.to_string());
                    continue;
                }
                volume.arm();
            }
            if visible {
                // Apps choose their channel layout from the system output, so
                // the 7.1 sink takes over while its device is the system output.
                if device.is_default {
                    let _ = make_default(&node_name).await;
                }
            } else {
                let _ = restore_physical_default_if_needed(&node_name, &device.node_name).await;
            }
            // With a ceiling pending, resume_ceiling unmutes the device along
            // with putting its volume back.
            if device_muted
                && library
                    .volume
                    .get(&key)
                    .is_none_or(|volume| volume.device_ceiling.is_none())
                && let Err(error) = unmute_behind_sink(&device.node_name, &node_name).await
            {
                self.errors.insert(key, error.to_string());
            }
        }
        Ok(())
    }

    pub fn errors_for_profile(
        &self,
        library: &Library,
        devices: &[DeviceInfo],
        id: &str,
    ) -> Option<String> {
        devices
            .iter()
            .filter(|device| device.effective_profile_id(&library.comparison_sets) == Some(id))
            .find_map(|device| self.errors.get(&device.key.as_storage_key()).cloned())
    }

    fn surround_node_names(&self) -> Vec<String> {
        self.filters
            .values()
            .filter(|active| active.visible && !active.volume_in_dsp)
            .map(|active| active.filter.node_name.clone())
            .collect()
    }

    /// The volume of each output whose sink applies it in the DSP.
    pub fn dsp_volume_levels(&self) -> Vec<(String, f64, bool)> {
        self.filters
            .iter()
            .filter_map(|(key, active)| {
                let v = active.filter.volume.as_ref()?;
                v.armed().then(|| (key.clone(), v.level(), v.muted()))
            })
            .collect()
    }

    /// MassiveEQ's sink for an output, when it is a visible system output.
    pub fn sink_node_name(&self, device_key: &str) -> Option<&str> {
        self.filters
            .get(device_key)
            .filter(|active| active.visible)
            .map(|active| active.filter.node_name.as_str())
    }

    pub fn active_count(&self) -> usize {
        self.filters.len()
    }

    pub fn status_json(&self) -> serde_json::Value {
        let active = self
            .filters
            .iter()
            .map(|(device, active)| {
                let scheduling_latency_frames = active.latency_frames.max(active.quantum.max(1));
                let calls = active.filter.stats.process_calls.load(std::sync::atomic::Ordering::Relaxed);
                let total = active.filter.stats.process_nanos_total.load(std::sync::atomic::Ordering::Relaxed);
                let average_nanos = if calls == 0 { 0.0 } else { total as f64 / calls as f64 };
                let deadline_nanos = active.quantum as f64 * 1_000_000_000.0 / active.sample_rate as f64;
                let cpu_percent = if deadline_nanos == 0.0 { 0.0 } else { average_nanos * 100.0 / deadline_nanos };
                let block_frames = active
                    .filter
                    .stats
                    .last_block_frames
                    .load(std::sync::atomic::Ordering::Relaxed);
                let ring_transit_nanos = active
                    .filter
                    .stats
                    .ring_transit_nanos
                    .load(std::sync::atomic::Ordering::Relaxed);
                let buffer_latency_frames = added_buffer_latency_frames(
                    block_frames,
                    active.sample_rate,
                    ring_transit_nanos,
                );
                let added_latency_frames = active.latency_frames.saturating_add(buffer_latency_frames);
                let rate = active.sample_rate.max(1) as f64;
                serde_json::json!({
                    "device": device,
                    "node": active.filter.node_name,
                    "sample_rate": active.sample_rate,
                    "quantum_capacity": active.quantum,
                    "block_frames": (block_frames > 0).then_some(block_frames),
                    "latency_frames": scheduling_latency_frames,
                    "latency_ms": scheduling_latency_frames as f64 * 1000.0 / rate,
                    "dsp_latency_frames": active.latency_frames,
                    "dsp_latency_ms": active.latency_frames as f64 * 1000.0 / rate,
                    "buffer_latency_frames": buffer_latency_frames,
                    "buffer_latency_ms": buffer_latency_frames as f64 * 1000.0 / rate,
                    "added_latency_frames": added_latency_frames,
                    "added_latency_ms": added_latency_frames as f64 * 1000.0 / rate,
                    "revision": active.revision,
                    "visible": active.visible,
                    "volume_in_dsp": active.volume_in_dsp,
                    "volume_level": active.filter.volume.as_ref().map(|volume| volume.level()),
                    "volume_db": active.filter.volume.as_ref().and_then(|volume| massiveeq_core::level_db(volume.level())),
                    "input_overflows": active.filter.stats.input_overflows.load(std::sync::atomic::Ordering::Relaxed),
                    "output_underflows": active.filter.stats.output_underflows.load(std::sync::atomic::Ordering::Relaxed),
                    "invalid_buffers": active.filter.stats.invalid_buffers.load(std::sync::atomic::Ordering::Relaxed),
                    "process_average_us": average_nanos / 1000.0,
                    "process_peak_us": active.filter.stats.process_nanos_peak.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1000.0,
                    "cpu_percent_of_deadline": cpu_percent,
                    "cpu_warning": cpu_percent >= 50.0,
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "kind": "native-rust-dsp",
            "active": active,
            "errors": self.errors,
        })
    }
}

/// Quantizes measured capture-to-playback ringbuffer transit into whole PipeWire
/// cycles: same-cycle handoffs report 0, while cross-cycle buffering reports 1-2
/// cycles and pause/suspend spikes are ignored.
fn added_buffer_latency_frames(
    block_frames: u32,
    sample_rate: u32,
    ring_transit_nanos: u64,
) -> u32 {
    if block_frames == 0 || sample_rate == 0 || ring_transit_nanos == 0 {
        return 0;
    }
    let block_nanos = block_frames as f64 * 1_000_000_000.0 / sample_rate as f64;
    let transit = ring_transit_nanos as f64;
    if transit < block_nanos * 0.5 || transit > block_nanos * 2.5 {
        return 0;
    }
    let cycles = (transit / block_nanos).round().clamp(1.0, 2.0) as u32;
    block_frames.saturating_mul(cycles)
}

/// Compiles `profile` for the rate the output runs at, leaving out the bands,
/// tilt shelves and GraphicEQ points that rate cannot play, as macOS does.
/// PipeWire may move a sink to a lower rate, such as 44.1 kHz for music or
/// 16 kHz for a Bluetooth call, while a band sits above the new Nyquist.
fn compile_for_rate(
    profile: &massiveeq_core::ProfileDocument,
    options: &CompileOptions,
) -> std::result::Result<CompiledProfile, massiveeq_dsp::CompileError> {
    let mut fitted = profile.clone();
    massiveeq_core::fit_to_sample_rate(&mut fitted, f64::from(options.sample_rate));
    compile_profile(&fitted, options)
}

fn compile_reference(
    edit: &crate::live_edit::Session,
    profile: &massiveeq_core::ProfileDocument,
    options: &CompileOptions,
) -> Result<CompiledProfile> {
    let key = (
        options.sample_rate,
        options.quantum,
        options.output_channels,
        asset_hashes(profile, &options.profile_dir)?,
    );
    let mut cache = edit
        .reference_cache
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(compiled) = cache.get(&key) {
        return Ok(compiled.clone());
    }
    let compiled = compile_for_rate(profile, options)?;
    cache.insert(key, compiled.clone());
    Ok(compiled)
}

fn asset_hashes(
    profile: &massiveeq_core::ProfileDocument,
    root: &std::path::Path,
) -> Result<Vec<String>> {
    profile
        .convolutions
        .iter()
        .map(|ir| Ok(massiveeq_sync::local::asset_hash(root, &ir.path)?))
        .collect()
}

fn playback_revision(
    storage: &Storage,
    library: &Library,
    device: &DeviceInfo,
    settings: device::GraphSettings,
    edits: &crate::live_edit::Sessions,
) -> Result<u64> {
    let key = device.key.as_storage_key();
    let bank = library.comparison_sets.get(&key).filter(|b| b.enabled);
    let mut signature = format!(
        "{settings:?}|{}|{}|{}|{bank:?}",
        device.channels, device.bypassed, library.global_bypass
    );
    if !library.global_bypass {
        let ids = bank
            .map(|b| b.profile_ids.as_slice())
            .or_else(|| library.assignments.get(&key).map(std::slice::from_ref))
            .context("missing assignment")?;
        for id in ids.iter().filter(|id| id.as_str() != COMPARISON_BYPASS_ID) {
            let (profile, trim) = storage.parsed_profile(library, id)?;
            signature.push_str(&format!("{id}|{trim}|{profile:?}"));
            let root = storage.profile_dir(id);
            signature.push_str(&format!("{:?}", asset_hashes(&profile, &root)?));
            if let Some(e) = edits
                .get(id)
                .filter(|e| !e.expired(std::time::Instant::now()))
            {
                signature.push_str(&format!(
                    "{:?}|{}|{:?}|{}|{:?}",
                    e.draft, e.trim, e.reference, e.hear_reference, e.hold_gain_db
                ));
            }
        }
    }
    Ok(stable_hash(&signature))
}

fn compile_output_with_edits(
    storage: &Storage,
    library: &Library,
    device: &DeviceInfo,
    settings: device::GraphSettings,
    edits: &crate::live_edit::Sessions,
) -> Result<(CompiledProfile, u64)> {
    if !library.global_bypass
        && let Some(bank) = library
            .comparison_sets
            .get(&device.key.as_storage_key())
            .filter(|bank| bank.enabled)
    {
        return compile_comparison_with_edits(
            storage,
            library,
            device,
            settings,
            bank,
            device.bypassed,
            Some(edits),
        );
    }
    if !library.global_bypass
        && let Some(id) = device.effective_profile_id(&library.comparison_sets)
        && let Some(edit) = edits.get(id)
        && !edit.expired(std::time::Instant::now())
    {
        let options = CompileOptions {
            sample_rate: settings.sample_rate,
            quantum: settings.quantum,
            output_channels: device.channels,
            manual_trim_db: edit.trim,
            profile_dir: storage.profile_dir(id),
        };
        let mut current = compile_for_rate(&edit.draft, &options)?;
        let mut revision = profile_revision(
            &edit.draft,
            edit.trim,
            device.bypassed,
            settings.sample_rate,
            settings.quantum,
            device.channels,
        );
        // While the tone generator plays, the gain stays where it was when
        // the tone started, for the starting sound too: A/B on a tone is then
        // exactly the difference between the two curves at that frequency.
        let tone_headroom = -1.0 - f64::from(crate::tone::MAX_LEVEL_DB);
        if let Some(held) = edit.hold_gain_db {
            hold_output_gain(&mut current, held, tone_headroom)?;
            revision ^= stable_hash(&format!("hold-gain|{held}")).rotate_left(29);
        }
        if let Some((reference, trim)) = &edit.reference {
            let mut original = compile_reference(
                edit,
                reference,
                &CompileOptions {
                    manual_trim_db: *trim,
                    ..options
                },
            )?;
            anyhow::ensure!(
                current.latency_frames == original.latency_frames,
                "Starting sound has different processing latency; capture a new starting sound"
            );
            let width = current.input_channels.max(original.input_channels);
            widen_input(&mut current, width)?;
            widen_input(&mut original, width)?;
            if let Some(held) = edit.hold_gain_db {
                hold_output_gain(&mut original, held, tone_headroom)?;
            } else {
                let current_level = perceived_output_level_db(&current);
                let reference_level = perceived_output_level_db(&original);
                let target = current_level.min(reference_level).min(0.0);
                attenuate_for_comparison(&mut current, target - current_level)?;
                attenuate_for_comparison(&mut original, target - reference_level)?;
            }
            revision ^= profile_revision(
                reference,
                *trim,
                edit.hear_reference,
                settings.sample_rate,
                settings.quantum,
                device.channels,
            )
            .rotate_left(17);
            if edit.hear_reference {
                current = original;
            }
        }
        if device.bypassed {
            let gain = perceived_output_level_db(&current).min(0.0);
            current = compile_level_matched_bypass(&current, gain)?;
        }
        return Ok((current, revision));
    }
    compile_output_state(storage, library, device, settings)
}

fn compile_output_state(
    storage: &Storage,
    library: &Library,
    device: &DeviceInfo,
    settings: device::GraphSettings,
) -> Result<(CompiledProfile, u64)> {
    if library.global_bypass {
        let compiled =
            compile_bypass_with_gain(settings.sample_rate, settings.quantum, device.channels, 0.0);
        let revision = stable_hash(&format!(
            "engine-off|{}|{}|{}",
            settings.sample_rate, settings.quantum, device.channels
        ));
        Ok((compiled, revision))
    } else {
        compile_runtime_profile(storage, library, device, settings, device.bypassed)
    }
}

fn device_has_runtime_profile(library: &Library, device_key: &str) -> bool {
    let comparison = library
        .comparison_sets
        .get(device_key)
        .filter(|comparison| comparison.enabled);
    if let Some(comparison) = comparison {
        return comparison.profile_ids.len() >= 2
            && comparison
                .profile_ids
                .iter()
                .all(|id| id == COMPARISON_BYPASS_ID || library.profiles.contains_key(id))
            && comparison
                .profile_ids
                .contains(&comparison.active_profile_id);
    }
    library
        .assignments
        .get(device_key)
        .is_some_and(|id| library.profiles.contains_key(id))
}

fn compile_runtime_profile(
    storage: &Storage,
    library: &Library,
    device: &DeviceInfo,
    settings: device::GraphSettings,
    bypassed: bool,
) -> Result<(CompiledProfile, u64)> {
    let key = device.key.as_storage_key();
    if let Some(comparison) = library
        .comparison_sets
        .get(&key)
        .filter(|comparison| comparison.enabled)
    {
        return compile_comparison_profile(
            storage, library, device, settings, comparison, bypassed,
        );
    }

    let profile_id = library
        .assignments
        .get(&key)
        .context("output has no assigned profile")?;
    let (profile, trim) = storage.parsed_profile(library, profile_id)?;
    let options = CompileOptions {
        sample_rate: settings.sample_rate,
        quantum: settings.quantum,
        output_channels: device.channels,
        manual_trim_db: trim,
        profile_dir: storage.profile_dir(profile_id),
    };
    let active = compile_for_rate(&profile, &options)?;
    let compiled = if bypassed {
        // Filters Off retains the active profile's clipping-safe perceived
        // level and reported endpoint latency. This makes it a comparison of
        // filters rather than a comparison of loudness or route stability.
        compile_level_matched_bypass(&active, perceived_output_level_db(&active).min(0.0))?
    } else {
        active
    };
    let revision = profile_revision(
        &profile,
        trim,
        bypassed,
        settings.sample_rate,
        settings.quantum,
        device.channels,
    );
    Ok((compiled, revision))
}

fn compile_comparison_profile(
    storage: &Storage,
    library: &Library,
    device: &DeviceInfo,
    settings: device::GraphSettings,
    comparison: &ComparisonSet,
    bypassed: bool,
) -> Result<(CompiledProfile, u64)> {
    compile_comparison_with_edits(
        storage, library, device, settings, comparison, bypassed, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn compile_comparison_with_edits(
    storage: &Storage,
    library: &Library,
    device: &DeviceInfo,
    settings: device::GraphSettings,
    comparison: &ComparisonSet,
    bypassed: bool,
    edits: Option<&crate::live_edit::Sessions>,
) -> Result<(CompiledProfile, u64)> {
    anyhow::ensure!(
        comparison.profile_ids.len() >= 2,
        "a comparison bank needs at least two candidates"
    );
    anyhow::ensure!(
        comparison
            .profile_ids
            .contains(&comparison.active_profile_id),
        "the active comparison candidate is not in the bank"
    );

    let mut candidates = Vec::with_capacity(comparison.profile_ids.len());
    let mut reference_levels = Vec::new();
    let mut signature = serde_json::to_string(comparison).unwrap_or_default();
    for profile_id in &comparison.profile_ids {
        if profile_id == COMPARISON_BYPASS_ID {
            signature.push_str("|bypass");
            continue;
        }
        let saved = storage.parsed_profile(library, profile_id)?;
        let edit = edits
            .and_then(|edits| edits.get(profile_id))
            .filter(|edit| !edit.expired(std::time::Instant::now()));
        let (profile, trim) = edit
            .map(|edit| (edit.draft.clone(), edit.trim))
            .unwrap_or(saved);
        let mut compiled = compile_for_rate(
            &profile,
            &CompileOptions {
                sample_rate: settings.sample_rate,
                quantum: settings.quantum,
                output_channels: device.channels,
                manual_trim_db: trim,
                profile_dir: storage.profile_dir(profile_id),
            },
        )?;
        reference_levels.push(perceived_output_level_db(&compiled));
        if let Some(edit) = edit
            && let Some((original, trim)) = &edit.reference
        {
            let reference = compile_reference(
                edit,
                original,
                &CompileOptions {
                    sample_rate: settings.sample_rate,
                    quantum: settings.quantum,
                    output_channels: device.channels,
                    manual_trim_db: *trim,
                    profile_dir: storage.profile_dir(profile_id),
                },
            )?;
            anyhow::ensure!(
                reference.latency_frames == compiled.latency_frames,
                "starting sound has incompatible latency"
            );
            reference_levels.push(perceived_output_level_db(&reference));
            signature.push_str(&format!(
                "|reference={:?}|trim={trim}|hear={}",
                original, edit.hear_reference
            ));
            if edit.hear_reference {
                compiled = reference;
            }
        }
        let perceived = perceived_output_level_db(&compiled);
        signature.push('|');
        signature.push_str(profile_id);
        signature.push('|');
        signature.push_str(&format!("{trim:.9}"));
        signature.push('|');
        signature.push_str(&serde_json::to_string(&profile).unwrap_or_default());
        candidates.push((profile_id.clone(), compiled, perceived));
    }

    anyhow::ensure!(
        !candidates.is_empty(),
        "a comparison bank needs at least one processed profile"
    );

    let latency = candidates
        .first()
        .map(|(_, compiled, _)| compiled.latency_frames)
        .unwrap_or_default();
    anyhow::ensure!(
        candidates
            .iter()
            .all(|(_, compiled, _)| compiled.latency_frames == latency),
        "comparison candidates have incompatible processing latency"
    );
    let target_level = reference_levels
        .into_iter()
        .fold(0.0_f64, f64::min)
        .min(0.0);
    // Every candidate runs on the same sink, as wide as the widest candidate.
    let sink_channels = candidates
        .iter()
        .map(|(_, compiled, _)| compiled.input_channels)
        .max()
        .unwrap_or(device.channels);
    let selected_id = if bypassed {
        COMPARISON_BYPASS_ID
    } else {
        comparison.active_profile_id.as_str()
    };
    let mut selected = if selected_id == COMPARISON_BYPASS_ID {
        compile_level_matched_bypass(&candidates[0].1, target_level)?
    } else {
        let (_, mut compiled, perceived) = candidates
            .into_iter()
            .find(|(id, _, _)| id == selected_id)
            .context("active comparison profile is unavailable")?;
        attenuate_for_comparison(&mut compiled, target_level - perceived)?;
        compiled
    };
    widen_input(&mut selected, sink_channels)?;
    selected.latency_frames = latency;
    signature.push_str(&format!(
        "|active={selected_id}|bypassed={bypassed}|target={target_level:.9}|{}|{}|{}",
        settings.sample_rate, settings.quantum, device.channels
    ));
    Ok((selected, stable_hash(&signature)))
}

/// Dry audio at `gain_db`, taking the same input channels as `active` so that
/// switching filters off never rebuilds the sink. A surround sink is downmixed.
fn compile_level_matched_bypass(active: &CompiledProfile, gain_db: f64) -> Result<CompiledProfile> {
    let mut dry = compile_bypass_with_gain(
        active.sample_rate,
        active.quantum,
        active.output_channels,
        gain_db,
    );
    widen_input(&mut dry, active.input_channels)?;
    dry.latency_frames = active.latency_frames;
    Ok(dry)
}

pub(crate) fn validate_comparison_set(
    storage: &Storage,
    library: &Library,
    device: &DeviceInfo,
    settings: device::GraphSettings,
    comparison: &ComparisonSet,
) -> Result<()> {
    compile_comparison_profile(storage, library, device, settings, comparison, false).map(|_| ())
}

fn profile_revision(
    profile: &massiveeq_core::ProfileDocument,
    trim: f64,
    bypassed: bool,
    sample_rate: u32,
    quantum: u32,
    channels: u32,
) -> u64 {
    let serialized = serde_json::to_string(profile).unwrap_or_default();
    stable_hash(&format!(
        "{serialized}|{trim:.9}|{bypassed}|{sample_rate}|{quantum}|{channels}"
    ))
}

/// Whether two DSP latencies, as frames at a rate, are the same length of
/// time. A resampled impulse response rounds to a slightly different length.
fn same_latency((frames, rate): (u32, u32), (other_frames, other_rate): (u32, u32)) -> bool {
    if rate == other_rate {
        return frames == other_frames;
    }
    let seconds = |frames: u32, rate: u32| frames as f64 / rate.max(1) as f64;
    (seconds(frames, rate) - seconds(other_frames, other_rate)).abs() <= 0.000_5
}

async fn normalize_virtual_nodes(keep: &[String]) -> Result<()> {
    // Do this outside the RT thread. WirePlumber may restore an old virtual
    // node volume even though MassiveEQ's DSP gain is already explicit.
    // Visible sinks keep theirs: it is the user's volume.
    sleep(Duration::from_millis(200)).await;
    let output = Command::new("pw-dump")
        .output()
        .await
        .context("could not run pw-dump")?;
    let objects: Vec<serde_json::Value> =
        serde_json::from_slice(&output.stdout).context("invalid pw-dump JSON")?;
    for id in own_hidden_nodes(&objects, std::process::id(), keep) {
        let status = Command::new("wpctl")
            .args(["set-volume", &id.to_string(), "1.0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .context("failed to normalize MassiveEQ virtual node volume")?;
        anyhow::ensure!(status.success(), "failed to set virtual nodes to unity");
    }
    Ok(())
}

/// This process's PipeWire nodes, except the ones named in `keep`.
fn own_hidden_nodes(objects: &[serde_json::Value], pid: u32, keep: &[String]) -> Vec<u64> {
    objects
        .iter()
        .filter(|object| {
            object.get("type").and_then(serde_json::Value::as_str)
                == Some("PipeWire:Interface:Node")
        })
        .filter_map(|object| {
            let props = object.pointer("/info/props")?;
            let process = props.get("application.process.id")?;
            let process = process
                .as_u64()
                .or_else(|| process.as_str()?.parse().ok())?;
            let name = props.get("node.name")?.as_str()?;
            (process == pid as u64 && !keep.iter().any(|kept| kept == name))
                .then(|| object.get("id")?.as_u64())
                .flatten()
        })
        .collect()
}

async fn restore_physical_default_if_needed(
    filter_node_name: &str,
    target_node_name: &str,
) -> Result<()> {
    if device::default_sink_name(&device::registry().await?).as_deref() == Some(filter_node_name) {
        make_default(target_node_name).await?;
    }
    Ok(())
}

async fn release_sink(active: &mut ActiveFilter, target: &str, route: bool) -> Result<()> {
    if active.filter.volume.is_some() {
        hand_back_volume(active)
            .await
            .context("could not restore device volume")?;
    }
    if route {
        restore_physical_default_if_needed(&active.filter.node_name, target).await?;
    }
    Ok(())
}

/// A node's volume and mute state as `wpctl get-volume` reports them.
#[derive(Debug, Clone, PartialEq)]
struct NodeVolume {
    volume: String,
    muted: bool,
}

fn parse_node_volume(text: &str) -> Option<NodeVolume> {
    let volume = text
        .trim()
        .strip_prefix("Volume:")?
        .split_whitespace()
        .next()?;
    volume.parse::<f64>().ok()?;
    Some(NodeVolume {
        volume: volume.to_owned(),
        muted: text.contains("[MUTED]"),
    })
}

async fn node_id(node_name: &str) -> Option<u32> {
    registry_id(&device::registry().await.ok()?, node_name)
}
fn registry_id(objects: &[serde_json::Value], name: &str) -> Option<u32> {
    let mut ids = objects
        .iter()
        .filter(|obj| {
            obj["type"] == "PipeWire:Interface:Node"
                && obj
                    .pointer("/info/props/node.name")
                    .and_then(|v| v.as_str())
                    == Some(name)
        })
        .filter_map(|obj| u32::try_from(obj["id"].as_u64()?).ok());
    let id = ids.next()?;
    ids.next().is_none().then_some(id)
}

pub async fn correct_jump(name: &str, guard: &crate::volume_guard::VolumeGuard) -> Result<()> {
    let id = node_id(name).await.context("missing sink")?;
    let actual = node_volume(name)
        .await
        .context("missing level")?
        .volume
        .parse()?;
    if node_id(name).await == Some(id)
        && let Some(level) = guard.correction(name, actual)
    {
        write_level(id, level).await?;
    }
    Ok(())
}

async fn node_volumes(names: Vec<String>) -> Vec<(String, NodeVolume)> {
    let mut volumes = Vec::new();
    for name in names {
        if let Some(volume) = node_volume(&name).await {
            volumes.push((name, volume));
        }
    }
    volumes
}

async fn node_volume(node_name: &str) -> Option<NodeVolume> {
    let id = node_id(node_name).await?;
    let output = Command::new("wpctl")
        .args(["get-volume", &id.to_string()])
        .output()
        .await
        .ok()?;
    parse_node_volume(&String::from_utf8_lossy(&output.stdout))
}

async fn set_node_volume(node_name: &str, volume: &NodeVolume) -> Result<()> {
    let id = node_id(node_name)
        .await
        .context("the MassiveEQ sink is not listed")?
        .to_string();
    for args in [
        ["set-volume", id.as_str(), volume.volume.as_str()],
        [
            "set-mute",
            id.as_str(),
            if volume.muted { "1" } else { "0" },
        ],
    ] {
        anyhow::ensure!(
            node_id(node_name).await == Some(id.parse()?),
            "sink changed"
        );
        let status = Command::new("wpctl")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .context("failed to restore the MassiveEQ sink volume")?;
        anyhow::ensure!(status.success(), "volume command failed");
    }
    let actual = node_volume(node_name)
        .await
        .context("cannot verify volume")?;
    anyhow::ensure!(
        actual.muted == volume.muted
            && (actual.volume.parse::<f64>()? - volume.volume.parse::<f64>()?).abs() <= 0.0051,
        "volume not restored"
    );
    Ok(())
}

/// Unmute a device whose mute its MassiveEQ sink now carries. The device stays
/// muted unless the sink is seen to be muted, so nothing becomes audible.
async fn unmute_behind_sink(device: &str, sink: &str) -> Result<()> {
    anyhow::ensure!(
        node_volume(sink).await.is_some_and(|volume| volume.muted),
        "the MassiveEQ sink did not take the mute"
    );
    let id = node_id(device).await.context("missing device")?.to_string();
    let status = Command::new("wpctl")
        .args(["set-mute", &id, "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .context("failed to unmute the device")?;
    anyhow::ensure!(status.success(), "could not unmute the device");
    Ok(())
}

/// Repeating a partial handoff must neither compound the attenuation nor
/// override a further manual reduction made while the command was pending.
fn handoff_target(
    ceiling: f64,
    current: f64,
    level: f64,
    muted: bool,
    hardware_muted: bool,
) -> NodeVolume {
    NodeVolume {
        volume: format!("{:.4}", handed_back_level(ceiling, level).min(current)),
        muted: muted || hardware_muted,
    }
}

async fn hand_back_volume(active: &mut ActiveFilter) -> Option<f64> {
    let device = &active.device_node_name;
    let hardware = node_volume(device).await?;
    let current = hardware.volume.parse::<f64>().ok()?;
    let ceiling = *active.handoff_ceiling.get_or_insert(current);
    let volume = active.filter.volume.as_ref()?;
    let target = handoff_target(
        ceiling,
        current,
        volume.level(),
        volume.muted(),
        hardware.muted,
    );
    set_node_volume(device, &target).await.ok()?;
    Some(ceiling)
}

/// The device volume (desktop scale, cubic) that sounds like `ceiling` with
/// MassiveEQ's `level` on top.
fn handed_back_level(ceiling: f64, level: f64) -> f64 {
    massiveeq_core::level_db(level).map_or(0.0, |db| ceiling * 10.0_f64.powf(db / 60.0))
}

/// Set a node's volume, 0 to 1 on the desktop scale, as `wpctl` does.
pub async fn resume_ceiling(name: &str, sink: &str, ceiling: f64, muted: bool) -> Result<()> {
    if device::default_sink_name(&device::registry().await?).as_deref() != Some(sink) {
        make_default(sink).await?;
    }
    anyhow::ensure!(
        node_volume(sink).await.is_some_and(|v| v.muted == muted),
        "sink not ready"
    );
    let hardware = node_volume(name).await.context("missing device")?;
    set_node_volume(
        name,
        &NodeVolume {
            volume: format!("{ceiling:.4}"),
            muted: hardware.muted && !muted,
        },
    )
    .await
}
async fn write_level(id: u32, level: f64) -> Result<()> {
    let id = id.to_string();
    let status = Command::new("wpctl")
        .args(["set-volume", id.as_str(), &format!("{level:.4}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .context("failed to set the output volume")?;
    anyhow::ensure!(status.success(), "failed to set the output volume");
    Ok(())
}

async fn make_default(node_name: &str) -> Result<()> {
    let id = node_id(node_name)
        .await
        .context("the MassiveEQ sink is not listed yet")?;
    let result = Command::new("wpctl")
        .args(["set-default", &id.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .context("failed to select the MassiveEQ sink")?;
    anyhow::ensure!(result.success(), "failed to select the MassiveEQ sink");
    anyhow::ensure!(
        device::default_sink_name(&device::registry().await?).as_deref() == Some(node_name),
        "default not confirmed"
    );
    Ok(())
}

fn stable_hash(value: &str) -> u64 {
    value.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x100000001b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use massiveeq_core::{DeviceKey, parse_text};

    #[test]
    fn live_drafts_switch_reference_at_one_level_and_expire_to_saved_audio() {
        use crate::live_edit::{LIVE_TIMEOUT, Reference, Request, Session, Sessions};
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = Library::default();
        let profile = storage.create_profile(&mut library, "Live").unwrap();
        let device = DeviceInfo {
            key: DeviceKey {
                backend: "test".into(),
                stable_id: "live".into(),
                route: "stereo".into(),
            },
            node_name: "live".into(),
            description: "Live".into(),
            channels: 2,
            connected: true,
            assigned_profile: Some(profile.id.clone()),
            bypassed: false,
            is_default: true,
        };
        library
            .assignments
            .insert(device.key.as_storage_key(), profile.id.clone());
        let settings = device::GraphSettings {
            sample_rate: 48000,
            quantum: 1024,
        };
        let session = Session::parse(
            &storage,
            &library,
            &profile.id,
            ":1.10",
            Request {
                text: "Filter: ON LS Fc 100 Hz Gain 8 dB Q 0.707".into(),
                trim: 0.0,
                reference: Some(Reference {
                    text: String::new(),
                    trim: 0.0,
                }),
                hear_reference: false,
                hold_gain_db: None,
            },
        )
        .unwrap();
        let mut edits = Sessions::from([(profile.id.clone(), session)]);
        let (current, revision) =
            compile_output_with_edits(&storage, &library, &device, settings, &edits).unwrap();
        edits.get_mut(&profile.id).unwrap().hear_reference = true;
        let (original, original_revision) =
            compile_output_with_edits(&storage, &library, &device, settings, &edits).unwrap();
        assert_ne!(revision, original_revision);
        assert_eq!(current.latency_frames, original.latency_frames);
        assert!(
            (perceived_output_level_db(&current) - perceived_output_level_db(&original)).abs()
                < 1e-9
        );
        assert!(current.analysis.final_peak_db <= -0.999);
        assert!(original.analysis.final_peak_db <= -0.999);
        assert!(
            storage
                .parsed_profile(&library, &profile.id)
                .unwrap()
                .0
                .filters
                .is_empty()
        );
        edits.get_mut(&profile.id).unwrap().renewed -= LIVE_TIMEOUT;
        let (expired, _) =
            compile_output_with_edits(&storage, &library, &device, settings, &edits).unwrap();
        let (saved, _) = compile_output_state(&storage, &library, &device, settings).unwrap();
        assert_eq!(
            expired.channels[0].gain_linear,
            saved.channels[0].gain_linear
        );
        library.global_bypass = true;
        let (dry, _) =
            compile_output_with_edits(&storage, &library, &device, settings, &edits).unwrap();
        assert_eq!(dry.channels[0].gain_linear, 1.0);
    }
    #[test]
    fn profile_revision_changes_for_audio_relevant_state() {
        let profile = parse_text("test", "Filter: ON PK Fc 1000 Hz Gain 3 dB Q 1");
        let base = profile_revision(&profile, 0.0, false, 48_000, 1_024, 2);
        assert_ne!(
            base,
            profile_revision(&profile, 1.0, false, 48_000, 1_024, 2)
        );
        assert_ne!(
            base,
            profile_revision(&profile, 0.0, true, 48_000, 1_024, 2)
        );
        assert_ne!(
            base,
            profile_revision(&profile, 0.0, false, 96_000, 1_024, 2)
        );
    }

    #[test]
    fn exact_registry_identity() {
        let node = |id, name| serde_json::json!({"type":"PipeWire:Interface:Node","id":id,"info":{"props":{"node.name":name}}});
        assert_eq!(
            registry_id(&[node(42, "dac.10"), node(71, "dac.1")], "dac.1"),
            Some(71)
        );
        assert_eq!(
            registry_id(&[node(42, "dac.1"), node(71, "dac.1")], "dac.1"),
            None
        );
    }

    #[test]
    fn output_ab_preserves_the_assigned_profiles_perceived_level() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = Library::default();
        let profile = storage
            .create_profile(&mut library, "A/B reference")
            .unwrap();
        storage
            .put_profile(
                &mut library,
                &profile.id,
                "A/B reference",
                "Filter: ON LSC Fc 90 Hz Gain 8 dB Q 0.707\nFilter: ON PK Fc 3500 Hz Gain -5 dB Q 1.4",
                0.0,
            )
            .unwrap();
        let device = DeviceInfo {
            key: DeviceKey {
                backend: "test".into(),
                stable_id: "headphones".into(),
                route: "stereo".into(),
            },
            node_name: "test.headphones".into(),
            description: "Headphones".into(),
            channels: 2,
            connected: true,
            assigned_profile: Some(profile.id.clone()),
            bypassed: false,
            is_default: false,
        };
        library
            .assignments
            .insert(device.key.as_storage_key(), profile.id);
        let settings = device::GraphSettings {
            sample_rate: 48_000,
            quantum: 1_024,
        };
        let (filtered, filtered_revision) =
            compile_runtime_profile(&storage, &library, &device, settings, false).unwrap();
        let (dry, dry_revision) =
            compile_runtime_profile(&storage, &library, &device, settings, true).unwrap();

        assert_ne!(filtered_revision, dry_revision);
        assert_eq!(filtered.latency_frames, dry.latency_frames);
        assert!(
            (perceived_output_level_db(&filtered) - perceived_output_level_db(&dry)).abs() < 1e-9
        );
    }

    #[test]
    fn a_profile_with_bands_above_a_new_rates_nyquist_still_compiles() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = Library::default();
        let profile = storage.create_profile(&mut library, "Bright").unwrap();
        storage
            .put_profile(
                &mut library,
                &profile.id,
                "Bright",
                "Preamp: -4 dB\nFilter: ON PK Fc 1000 Hz Gain -3 dB Q 1\n\
                 Filter: ON HSC Fc 10000 Hz Gain 4 dB Q 0.7\n\
                 Filter: ON PK Fc 21000 Hz Gain 2 dB Q 2\n\
                 GraphicEQ: 100 0; 4000 2; 20000 6",
                0.0,
            )
            .unwrap();
        let device = DeviceInfo {
            key: DeviceKey {
                backend: "test".into(),
                stable_id: "headset".into(),
                route: "stereo".into(),
            },
            node_name: "test.headset".into(),
            description: "Headset".into(),
            channels: 2,
            connected: true,
            assigned_profile: Some(profile.id.clone()),
            bypassed: false,
            is_default: false,
        };
        library
            .assignments
            .insert(device.key.as_storage_key(), profile.id);
        // 44.1 kHz music and a 16 kHz Bluetooth call put bands past Nyquist.
        for sample_rate in [48_000, 44_100, 16_000] {
            let settings = device::GraphSettings {
                sample_rate,
                quantum: 1_024,
            };
            let (compiled, _) =
                compile_runtime_profile(&storage, &library, &device, settings, false).unwrap();
            assert_eq!(compiled.sample_rate, sample_rate);
        }
    }

    #[test]
    fn engine_off_is_true_zero_db_dry_audio() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = Library::default();
        let profile = storage.create_profile(&mut library, "Loud EQ").unwrap();
        storage
            .put_profile(
                &mut library,
                &profile.id,
                "Loud EQ",
                "Filter: ON PK Fc 1000 Hz Gain 12 dB Q 1",
                0.0,
            )
            .unwrap();
        let device = DeviceInfo {
            key: DeviceKey {
                backend: "test".into(),
                stable_id: "headphones".into(),
                route: "stereo".into(),
            },
            node_name: "test.headphones".into(),
            description: "Headphones".into(),
            channels: 2,
            connected: true,
            assigned_profile: Some(profile.id.clone()),
            bypassed: true,
            is_default: false,
        };
        library
            .assignments
            .insert(device.key.as_storage_key(), profile.id);
        library.global_bypass = true;
        let (dry, _) = compile_output_state(
            &storage,
            &library,
            &device,
            device::GraphSettings {
                sample_rate: 48_000,
                quantum: 1_024,
            },
        )
        .unwrap();

        assert_eq!(dry.latency_frames, 0);
        assert_eq!(perceived_output_level_db(&dry), 0.0);
        assert!(dry.channels.iter().all(|channel| {
            channel.gain_linear == 1.0
                && channel.biquads.is_empty()
                && channel.convolutions.is_empty()
        }));
    }

    #[test]
    fn level_matched_convolution_bypass_preserves_endpoint_latency() {
        let mut active = compile_bypass_with_gain(48_000, 128, 2, -2.0);
        for channel in &mut active.channels {
            channel.convolutions.push(massiveeq_dsp::ConvolutionKernel {
                sample_rate: 48_000,
                impulse: vec![0.0; 18],
                latency_frames: 145,
            });
        }
        active.latency_frames = 145;

        let dry = compile_level_matched_bypass(&active, -2.0).unwrap();
        assert_eq!(dry.latency_frames, 145);
        assert!(
            dry.channels
                .iter()
                .all(|channel| { channel.biquads.is_empty() && channel.convolutions.is_empty() })
        );
    }

    #[test]
    fn handoff_retry_preserves_mute_and_never_raises_a_turn_down() {
        let first = super::handoff_target(1., 1., 0.2, true, false);
        assert!(first.muted);
        let applied = first.volume.parse::<f64>().unwrap();
        assert!((applied.powi(3) - 0.01).abs() < 0.0001);
        assert_eq!(first, super::handoff_target(1., applied, 0.2, false, true));
        assert_eq!(
            super::handoff_target(1., 0.1, 0.2, false, false).volume,
            "0.1000"
        );
    }

    #[test]
    fn the_device_takes_the_dsp_volume_back_at_the_same_loudness() {
        // Device at 100%, MassiveEQ at -30 dB: the device goes to -30 dB on
        // its cubic scale, 0.316.
        let level = super::handed_back_level(1.0, 0.4);
        assert!((60.0 * level.log10() + 30.0).abs() < 1e-9);
        // A device ceiling of 50% (-18 dB) stays under it.
        let level = super::handed_back_level(0.5, 0.8);
        assert!((60.0 * (level / 0.5).log10() + 10.0).abs() < 1e-9);
        assert_eq!(super::handed_back_level(1.0, 0.0), 0.0);
    }

    #[test]
    fn latency_is_compared_as_time_across_rates() {
        assert!(super::same_latency((512, 48_000), (512, 48_000)));
        assert!(!super::same_latency((512, 48_000), (513, 48_000)));
        // A resampled IR: 512 frames at 48 kHz is 470.4 at 44.1 kHz.
        assert!(super::same_latency((512, 48_000), (470, 44_100)));
        assert!(super::same_latency((0, 48_000), (0, 96_000)));
        assert!(!super::same_latency((512, 48_000), (2048, 96_000)));
    }

    #[test]
    fn parses_wpctl_volume() {
        assert_eq!(
            super::parse_node_volume("Volume: 0.42 [MUTED]\n"),
            Some(super::NodeVolume {
                volume: "0.42".into(),
                muted: true
            })
        );
        assert_eq!(
            super::parse_node_volume("Volume: 1.00").map(|volume| volume.muted),
            Some(false)
        );
        assert_eq!(super::parse_node_volume("Error"), None);
    }

    #[test]
    fn filters_off_on_a_surround_profile_keeps_the_71_sink() {
        let mut active = compile_bypass_with_gain(48_000, 128, 2, -2.0);
        active.input_channels = 8;
        let dry = compile_level_matched_bypass(&active, -2.0).unwrap();
        assert_eq!(dry.input_channels, 8);
        assert!(dry.downmix.is_some());
        assert!(dry.routes.is_empty());
    }

    #[test]
    fn three_way_comparison_uses_one_safe_perceived_level() {
        let temp = tempfile::tempdir().unwrap();
        let storage = Storage::new(temp.path().join("data"), temp.path().join("config")).unwrap();
        let mut library = Library::default();
        let flat = storage.create_profile(&mut library, "Flat").unwrap();
        let bass = storage.create_profile(&mut library, "Bass").unwrap();
        storage
            .put_profile(
                &mut library,
                &bass.id,
                "Bass",
                "Filter: ON LSC Fc 100 Hz Gain 6 dB Q 0.707",
                0.0,
            )
            .unwrap();
        let presence = storage.create_profile(&mut library, "Presence").unwrap();
        storage
            .put_profile(
                &mut library,
                &presence.id,
                "Presence",
                "Filter: ON PK Fc 3000 Hz Gain 4 dB Q 1.2",
                0.0,
            )
            .unwrap();
        let device = DeviceInfo {
            key: DeviceKey {
                backend: "test".into(),
                stable_id: "airpods".into(),
                route: "a2dp-sink".into(),
            },
            node_name: "test.airpods".into(),
            description: "AirPods".into(),
            channels: 2,
            connected: true,
            assigned_profile: None,
            bypassed: false,
            is_default: false,
        };
        let ids = vec![
            COMPARISON_BYPASS_ID.to_owned(),
            flat.id,
            bass.id,
            presence.id,
        ];
        let mut levels = Vec::new();
        for active in &ids {
            let comparison = ComparisonSet {
                profile_ids: ids.clone(),
                active_profile_id: active.clone(),
                enabled: true,
            };
            let (compiled, _) = compile_comparison_profile(
                &storage,
                &library,
                &device,
                device::GraphSettings {
                    sample_rate: 48_000,
                    quantum: 256,
                },
                &comparison,
                false,
            )
            .unwrap();
            assert_eq!(compiled.latency_frames, 0);
            levels.push(perceived_output_level_db(&compiled));
        }
        assert!(
            levels
                .windows(2)
                .all(|pair| (pair[0] - pair[1]).abs() < 1e-9)
        );
        assert!(levels[0] <= -1.0);
    }

    #[test]
    fn ringbuffer_transit_quantizes_same_cycle_and_cross_cycle_delays() {
        // 1024 frames @ 48 kHz = 21.333 ms per cycle.
        assert_eq!(added_buffer_latency_frames(1_024, 48_000, 0), 0);
        // Same-cycle handoff (~0.3 ms) adds 0 frames.
        assert_eq!(added_buffer_latency_frames(1_024, 48_000, 300_000), 0);
        // Cross-cycle handoff (~21.3 ms) adds 1 cycle (1024 frames).
        assert_eq!(
            added_buffer_latency_frames(1_024, 48_000, 21_333_000),
            1_024
        );
        // Pause/suspend spike (>2.5 cycles) is ignored.
        assert_eq!(added_buffer_latency_frames(1_024, 48_000, 250_000_000), 0);
    }
}
