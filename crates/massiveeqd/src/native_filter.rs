use anyhow::{Context, Result};
use massiveeq_core::DeviceInfo;
use massiveeq_dsp::{AudioEngine, DspVolume, LatestProcessor, ProfileProcessor};
use pipewire as pw;
use pw::{properties::properties, spa};
use rtrb::{Consumer, Producer, RingBuffer};
use spa::pod::Pod;
use std::{
    mem,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Default)]
pub struct NativeStats {
    pub input_overflows: AtomicU64,
    pub output_underflows: AtomicU64,
    pub invalid_buffers: AtomicU64,
    pub process_calls: AtomicU64,
    pub process_nanos_total: AtomicU64,
    pub process_nanos_peak: AtomicU64,
    pub last_block_frames: AtomicU32,
    pub last_capture_nanos: AtomicU64,
    pub ring_transit_nanos: AtomicU64,
}

/// Asks a PipeWire thread to stop and wakes its loop to notice.
pub(crate) struct StopSignal {
    flag: Arc<AtomicBool>,
    wake: pw::channel::Sender<()>,
}

impl StopSignal {
    /// The signal, and what the thread watches: the flag and a receiver to
    /// attach to its loop.
    pub(crate) fn new() -> (Self, Arc<AtomicBool>, pw::channel::Receiver<()>) {
        let flag = Arc::new(AtomicBool::new(false));
        let (wake, woken) = pw::channel::channel();
        (
            Self {
                flag: flag.clone(),
                wake,
            },
            flag,
            woken,
        )
    }

    pub(crate) fn request(&self) {
        self.flag.store(true, Ordering::Release);
        let _ = self.wake.send(());
    }
}

pub struct NativeFilter {
    updates: Arc<LatestProcessor>,
    retired: Consumer<Box<ProfileProcessor>>,
    stop: StopSignal,
    thread: Option<JoinHandle<Result<()>>>,
    pub stats: Arc<NativeStats>,
    pub node_name: String,
    /// The rate PipeWire negotiated for the sink, 0 until it has.
    stream_rate: Arc<AtomicU32>,
    /// Set when MassiveEQ applies the sink's volume itself.
    pub volume: Option<Arc<DspVolume>>,
}

impl NativeFilter {
    pub fn spawn(
        device: DeviceInfo,
        initial: Box<ProfileProcessor>,
        sample_rate: u32,
        quantum: u32,
        latency_frames: u32,
        rate_changed: Option<tokio::sync::mpsc::Sender<()>>,
        volume: Option<Arc<DspVolume>>,
    ) -> Result<Self> {
        let updates = Arc::new(LatestProcessor::default());
        let update_consumer = updates.clone();
        let (retire_producer, retired) = RingBuffer::new(4);
        let audio_capacity =
            quantum as usize * massiveeq_dsp::RATE_HEADROOM * device.channels as usize * 4;
        let (audio_producer, audio_consumer) = RingBuffer::new(audio_capacity.max(1024));
        let (stop, thread_stop, woken) = StopSignal::new();
        let stats = Arc::new(NativeStats::default());
        let safe_name = stable_hash(&device.key.as_storage_key());
        let node_name = node_name_for(&device.key.as_storage_key());
        let thread_stats = stats.clone();
        let thread_node_name = node_name.clone();
        let stream_rate = Arc::new(AtomicU32::new(0));
        let thread_rate = stream_rate.clone();
        let thread_volume = volume.clone();
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name(format!("massiveeq-{safe_name:x}"))
            .spawn(move || {
                run_filter_pair(
                    &device,
                    initial,
                    update_consumer,
                    retire_producer,
                    audio_producer,
                    audio_consumer,
                    thread_stop,
                    woken,
                    thread_stats,
                    &thread_node_name,
                    sample_rate,
                    quantum,
                    latency_frames,
                    thread_rate,
                    rate_changed,
                    thread_volume,
                    started_tx,
                )
            })
            .context("failed to start the native PipeWire filter thread")?;
        match started_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Self {
                updates,
                retired,
                stop,
                thread: Some(thread),
                stats,
                node_name,
                stream_rate,
                volume,
            }),
            Ok(Err(message)) => {
                stop.request();
                let _ = thread.join();
                anyhow::bail!(message)
            }
            Err(_) => {
                stop.request();
                anyhow::bail!("native PipeWire filter did not start within three seconds")
            }
        }
    }

    pub fn update(&mut self, processor: Box<ProfileProcessor>) -> Result<()> {
        self.reap();
        self.updates.publish(processor);
        Ok(())
    }

    /// The rate the device runs at for this sink, once PipeWire has chosen it.
    pub fn stream_rate(&self) -> Option<u32> {
        Some(self.stream_rate.load(Ordering::Acquire)).filter(|rate| *rate > 0)
    }

    pub fn reap(&mut self) {
        while let Ok(processor) = self.retired.pop() {
            drop(processor);
        }
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_some_and(JoinHandle::is_finished)
    }

    pub fn stop(mut self) {
        self.stop.request();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for NativeFilter {
    fn drop(&mut self) {
        self.stop.request();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_filter_pair(
    device: &DeviceInfo,
    initial: Box<ProfileProcessor>,
    updates: Arc<LatestProcessor>,
    retired: Producer<Box<ProfileProcessor>>,
    mut audio_producer: Producer<f32>,
    mut audio_consumer: Consumer<f32>,
    stop: Arc<AtomicBool>,
    woken: pw::channel::Receiver<()>,
    stats: Arc<NativeStats>,
    node_name: &str,
    sample_rate: u32,
    quantum: u32,
    latency_frames: u32,
    stream_rate: Arc<AtomicU32>,
    rate_changed: Option<tokio::sync::mpsc::Sender<()>>,
    volume: Option<Arc<DspVolume>>,
    started: mpsc::SyncSender<std::result::Result<(), String>>,
) -> Result<()> {
    let result = (|| -> Result<()> {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&mainloop, None)?;
        let core = context.connect_rc(None)?;
        let channels = device.channels as usize;
        let input_channels = initial.input_channels();
        // A surround sink is a real, selectable output: apps only send 7.1 to
        // an output that advertises it, and the physical device is stereo.
        let surround = input_channels > channels;
        // A 7.1 sink, or one whose volume MassiveEQ applies, stands in for
        // its device as the system output, so the volume keys reach it.
        let visible = surround || volume.is_some();
        let link_group = format!(
            "massiveeq-link-{:x}",
            stable_hash(&device.key.as_storage_key())
        );
        let node_group = format!(
            "massiveeq-group-{:x}",
            stable_hash(&device.key.as_storage_key())
        );
        let position = positions(channels).join(",");
        let input_position = positions(input_channels).join(",");
        // A zero-latency suggestion lets low-latency device drivers pull the
        // complete graph at their minimum quantum. That is useful for live
        // monitoring, but leaves needlessly little scheduling margin for a
        // system-wide music processor. Keep the DSP's inherent latency while
        // requesting at least the session quantum for stable playback.
        let scheduling_latency_frames = scheduling_latency_frames(latency_frames, quantum);
        let latency = format!("{scheduling_latency_frames}/{sample_rate}");
        let channel_count = channels.to_string();
        let input_channel_count = input_channels.to_string();
        let description = if surround {
            format!("MassiveEQ 7.1 — {}", device.description)
        } else {
            format!("MassiveEQ — {}", device.description)
        };
        let target = format!(r#"{{ "node.name": "{}" }}"#, device.node_name);

        let capture_props = properties! {
            *pw::keys::NODE_NAME => node_name,
            *pw::keys::NODE_DESCRIPTION => description,
            *pw::keys::MEDIA_CLASS => "Audio/Sink",
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "DSP",
            *pw::keys::NODE_VIRTUAL => "true",
            *pw::keys::NODE_LINK_GROUP => link_group.clone(),
            *pw::keys::NODE_GROUP => node_group.clone(),
            *pw::keys::NODE_LATENCY => latency.clone(),
            *pw::keys::AUDIO_CHANNELS => input_channel_count,
            "audio.position" => input_position,
            "filter.smart" => "true",
            "filter.smart.name" => link_group.clone(),
            "filter.smart.targetable" => if visible { "true" } else { "false" },
            "filter.smart.target" => target,
            "node.hidden" => if visible { "false" } else { "true" },
            "node.stream.restore-props" => "false",
            // A visible sink's volume is the user's. With the volume in the
            // DSP, MassiveEQ reshapes PipeWire's to its own decibel scale.
            "channelmix.lock-volumes" => if visible { "false" } else { "true" },
            "resample.disable" => "true",
        };
        let playback_props = properties! {
            *pw::keys::NODE_NAME => format!("massiveeq.output.{:x}", stable_hash(&device.key.as_storage_key())),
            *pw::keys::MEDIA_CLASS => "Stream/Output/Audio",
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "DSP",
            *pw::keys::NODE_LINK_GROUP => link_group,
            *pw::keys::NODE_GROUP => node_group,
            *pw::keys::NODE_PASSIVE => "true",
            *pw::keys::NODE_DONT_RECONNECT => "true",
            *pw::keys::TARGET_OBJECT => device.node_name.clone(),
            *pw::keys::STREAM_DONT_REMIX => "true",
            *pw::keys::NODE_LATENCY => latency,
            *pw::keys::AUDIO_CHANNELS => channel_count,
            "audio.position" => position.as_str(),
            "node.stream.restore-props" => "false",
            "node.hidden" => "true",
            "channelmix.lock-volumes" => "true",
            "resample.disable" => "true",
        };

        let capture = pw::stream::StreamBox::new(&core, "MassiveEQ input", capture_props)?;
        let playback = pw::stream::StreamBox::new(&core, "MassiveEQ output", playback_props)?;
        let mut engine =
            AudioEngine::new(initial, updates, retired, stream_rate.clone(), sample_rate);
        if let Some(volume) = &volume {
            engine = engine.with_volume(volume.clone());
        }
        let epoch = std::time::Instant::now();
        let control_volume = volume.clone();
        let capture_stats = stats.clone();
        let capture_rate = stream_rate.clone();
        let capture_epoch = epoch;
        let streaming = std::rc::Rc::new(std::cell::Cell::new(false));
        let capture_streaming = streaming.clone();
        let _capture_listener = capture
            .add_local_listener_with_user_data(engine)
            .state_changed(move |_, _, _, state| {
                capture_streaming.set(matches!(state, pw::stream::StreamState::Streaming));
            })
            // Volume keys and mixers set the sink's volume; with the volume in
            // the DSP, PipeWire leaves the samples alone and reports it here.
            .control_info(move |_, _, id, control| {
                let Some(volume) = &control_volume else {
                    return;
                };
                // SAFETY: PipeWire passes a valid control for this callback,
                // whose values array holds n_values floats.
                let values = unsafe {
                    let Some(control) = control.as_ref() else {
                        return;
                    };
                    if control.values.is_null() {
                        return;
                    }
                    std::slice::from_raw_parts(control.values, control.n_values as usize)
                };
                match id {
                    spa::sys::SPA_PROP_channelVolumes => volume.set_channel_volumes(values),
                    spa::sys::SPA_PROP_mute if volume.armed() => {
                        volume.set_muted(values.first().is_some_and(|value| *value > 0.5))
                    }
                    _ => {}
                }
            })
            .process(move |stream, engine| {
                // Samples arrive at the rate the device's clock runs at, which
                // PipeWire switches to suit the music when it is allowed to;
                // the stream format keeps the rate it was first linked at.
                if let Ok(time) = stream.time() {
                    let rate = time.rate();
                    if rate.num == 1 && rate.denom > 0 {
                        capture_rate.store(rate.denom, Ordering::Relaxed);
                    }
                }
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let Some(data) = buffer.datas_mut().first_mut() else {
                    capture_stats
                        .invalid_buffers
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let offset = data.chunk().offset() as usize;
                let size = data.chunk().size() as usize;
                let Some(bytes) = data.data() else {
                    capture_stats
                        .invalid_buffers
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let Some(bytes) = bytes.get(offset..offset.saturating_add(size)) else {
                    capture_stats
                        .invalid_buffers
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let Ok(samples) = bytemuck::try_cast_slice::<u8, f32>(bytes) else {
                    capture_stats
                        .invalid_buffers
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let started = std::time::Instant::now();
                let processed = engine.process(samples);
                let elapsed = started.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                if let Some(block_frames) = samples
                    .len()
                    .checked_div(input_channels)
                    .map(|frames| frames.min(u32::MAX as usize) as u32)
                    .filter(|frames| *frames > 0)
                {
                    capture_stats
                        .last_block_frames
                        .store(block_frames, Ordering::Relaxed);
                }
                capture_stats
                    .process_nanos_total
                    .fetch_add(elapsed, Ordering::Relaxed);
                capture_stats
                    .process_nanos_peak
                    .fetch_max(elapsed, Ordering::Relaxed);
                if !push_block(&mut audio_producer, processed) {
                    capture_stats
                        .input_overflows
                        .fetch_add(1, Ordering::Relaxed);
                }
                if !processed.is_empty() {
                    let finished = capture_epoch.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                    capture_stats
                        .last_capture_nanos
                        .store(finished, Ordering::Release);
                }
                capture_stats.process_calls.fetch_add(1, Ordering::Release);
            })
            .register()?;

        let playback_stats = stats.clone();
        let playback_epoch = epoch;
        let _playback_listener = playback
            .add_local_listener_with_user_data(0_u64)
            .process(move |stream, last_capture_call| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let requested_frames = buffer.requested() as usize;
                let Some(data) = buffer.datas_mut().first_mut() else {
                    playback_stats
                        .invalid_buffers
                        .fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let stride = mem::size_of::<f32>() * channels;
                let byte_len = {
                    let Some(bytes) = data.data() else {
                        playback_stats
                            .invalid_buffers
                            .fetch_add(1, Ordering::Relaxed);
                        return;
                    };
                    let byte_len = if requested_frames == 0 {
                        bytes.len()
                    } else {
                        requested_frames.saturating_mul(stride).min(bytes.len())
                    };
                    // Whole frames only: a partial one would shift every
                    // later sample to the next channel.
                    let byte_len = byte_len - byte_len % stride;
                    let Ok(samples) =
                        bytemuck::try_cast_slice_mut::<u8, f32>(&mut bytes[..byte_len])
                    else {
                        playback_stats
                            .invalid_buffers
                            .fetch_add(1, Ordering::Relaxed);
                        return;
                    };
                    let capture_call = playback_stats.process_calls.load(Ordering::Acquire);
                    // A passive output can be scheduled while its sink is idle.
                    // Silence in that state is intentional, not an audio XRUN.
                    // Count missing samples only when fresh captured audio was
                    // expected in this playback cycle.
                    let fresh_input = capture_call != *last_capture_call;
                    let missing =
                        samples.len() - pop_frames(&mut audio_consumer, samples, channels);
                    let underflowed = missing > 0;
                    if underflowed && fresh_input {
                        playback_stats
                            .output_underflows
                            .fetch_add(missing as u64, Ordering::Relaxed);
                    }
                    if fresh_input && !underflowed && !samples.is_empty() {
                        let capture_nanos =
                            playback_stats.last_capture_nanos.load(Ordering::Acquire);
                        if capture_nanos > 0 {
                            let now_nanos =
                                playback_epoch.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                            playback_stats
                                .ring_transit_nanos
                                .store(now_nanos.saturating_sub(capture_nanos), Ordering::Relaxed);
                        }
                    }
                    *last_capture_call = capture_call;
                    byte_len
                };
                let chunk = data.chunk_mut();
                *chunk.offset_mut() = 0;
                *chunk.stride_mut() = stride as i32;
                *chunk.size_mut() = byte_len as u32;
            })
            .register()?;

        // No rate: both streams follow the graph instead of pinning it.
        let capture_format = audio_format(input_channels as u32)?;
        let playback_format = audio_format(channels as u32)?;
        let mut capture_params =
            [Pod::from_bytes(&capture_format).context("invalid capture format")?];
        let mut playback_params =
            [Pod::from_bytes(&playback_format).context("invalid playback format")?];
        playback.connect(
            spa::utils::Direction::Output,
            None,
            pw::stream::StreamFlags::AUTOCONNECT
                | pw::stream::StreamFlags::MAP_BUFFERS
                | pw::stream::StreamFlags::RT_PROCESS
                | pw::stream::StreamFlags::DONT_RECONNECT,
            &mut playback_params,
        )?;
        capture.connect(
            spa::utils::Direction::Input,
            None,
            pw::stream::StreamFlags::MAP_BUFFERS
                | pw::stream::StreamFlags::RT_PROCESS
                | pw::stream::StreamFlags::DRIVER,
            &mut capture_params,
        )?;

        // Sleep until PipeWire or a stop request wakes the loop. Only while
        // audio flows does it also look for a rate change every 50 ms, to
        // tell the service off the RT thread so it builds a new chain.
        let _woken = woken.attach(mainloop.loop_(), |()| {});
        let _ = started.send(Ok(()));
        let mut reported_rate = 0;
        while !stop.load(Ordering::Acquire) {
            let timeout = if streaming.get() {
                pw::loop_::Timeout::Finite(Duration::from_millis(50))
            } else {
                pw::loop_::Timeout::Infinite
            };
            mainloop.loop_().iterate(timeout);
            let rate = stream_rate.load(Ordering::Relaxed);
            if rate != reported_rate
                && let Some(events) = &rate_changed
                && events.try_send(()).is_ok()
            {
                reported_rate = rate;
            }
        }
        Ok(())
    })();
    if let Err(error) = &result {
        let _ = started.send(Err(error.to_string()));
    }
    result
}

/// Queues a whole block of interleaved audio, or none of it when it does not
/// fit, so the ring always holds whole frames.
fn push_block(producer: &mut Producer<f32>, block: &[f32]) -> bool {
    match producer.write_chunk_uninit(block.len()) {
        Ok(chunk) => {
            chunk.fill_from_iter(block.iter().copied());
            true
        }
        Err(_) => false,
    }
}

/// Fills `output` with the whole frames queued, up to its length, and the
/// rest with silence. Returns how many samples came from the queue.
fn pop_frames(consumer: &mut Consumer<f32>, output: &mut [f32], channels: usize) -> usize {
    let available = consumer.slots().min(output.len());
    let count = available - available % channels.max(1);
    if let Ok(chunk) = consumer.read_chunk(count) {
        let (first, second) = chunk.as_slices();
        output[..first.len()].copy_from_slice(first);
        output[first.len()..count].copy_from_slice(second);
        chunk.commit_all();
    }
    output[count..].fill(0.0);
    count
}

fn audio_format(channels: u32) -> Result<Vec<u8>> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_channels(channels);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    for (slot, name) in position.iter_mut().zip(positions(channels as usize)) {
        *slot = match *name {
            "MONO" => spa::sys::SPA_AUDIO_CHANNEL_MONO,
            "FL" => spa::sys::SPA_AUDIO_CHANNEL_FL,
            "FR" => spa::sys::SPA_AUDIO_CHANNEL_FR,
            "FC" => spa::sys::SPA_AUDIO_CHANNEL_FC,
            "LFE" => spa::sys::SPA_AUDIO_CHANNEL_LFE,
            "RL" => spa::sys::SPA_AUDIO_CHANNEL_RL,
            "RR" => spa::sys::SPA_AUDIO_CHANNEL_RR,
            "SL" => spa::sys::SPA_AUDIO_CHANNEL_SL,
            "SR" => spa::sys::SPA_AUDIO_CHANNEL_SR,
            _ => spa::sys::SPA_AUDIO_CHANNEL_UNKNOWN,
        };
    }
    info.set_position(position);
    Ok(spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
            id: spa::param::ParamType::EnumFormat.as_raw(),
            properties: info.into(),
        }),
    )?
    .0
    .into_inner())
}

/// Speaker positions for a channel count MassiveEQ runs at.
fn positions(channels: usize) -> &'static [&'static str] {
    match channels {
        1 => &["MONO"],
        8 => &massiveeq_core::SURROUND_71_POSITIONS,
        _ => &["FL", "FR"],
    }
}

/// PipeWire node name of the MassiveEQ sink in front of an output.
pub fn node_name_for(device_key: &str) -> String {
    format!("massiveeq.{:x}", stable_hash(device_key))
}

fn stable_hash(value: &str) -> u64 {
    value.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x100000001b3)
    })
}

fn scheduling_latency_frames(dsp_latency_frames: u32, session_quantum: u32) -> u32 {
    dsp_latency_frames.max(session_quantum.max(1))
}

#[cfg(test)]
mod tests {
    use super::{pop_frames, push_block, scheduling_latency_frames};
    use rtrb::RingBuffer;

    #[test]
    fn a_block_that_does_not_fit_is_dropped_whole() {
        let (mut producer, mut consumer) = RingBuffer::new(5);
        assert!(push_block(&mut producer, &[1.0, 2.0, 3.0, 4.0]));
        // A second stereo block would only half fit: none of it goes in.
        assert!(!push_block(&mut producer, &[5.0, 6.0]));
        let mut output = [9.0; 6];
        assert_eq!(pop_frames(&mut consumer, &mut output, 2), 4);
        assert_eq!(output, [1.0, 2.0, 3.0, 4.0, 0.0, 0.0]);
    }

    #[test]
    fn playback_takes_whole_frames_and_keeps_the_channels_in_place() {
        let (mut producer, mut consumer) = RingBuffer::new(16);
        assert!(push_block(
            &mut producer,
            &[1.0, -1.0, 2.0, -2.0, 3.0, -3.0]
        ));
        // An output buffer with room for 1.5 frames takes one.
        let mut output = [9.0; 3];
        assert_eq!(pop_frames(&mut consumer, &mut output, 2), 2);
        assert_eq!(output, [1.0, -1.0, 0.0]);
        let mut output = [9.0; 4];
        assert_eq!(pop_frames(&mut consumer, &mut output, 2), 4);
        assert_eq!(output, [2.0, -2.0, 3.0, -3.0]);
    }

    #[test]
    fn parametric_processing_requests_the_session_quantum() {
        assert_eq!(scheduling_latency_frames(0, 1024), 1024);
    }

    #[test]
    fn convolution_keeps_larger_inherent_latency() {
        assert_eq!(scheduling_latency_frames(1536, 1024), 1536);
    }

    #[test]
    fn scheduling_latency_is_never_zero() {
        assert_eq!(scheduling_latency_frames(0, 0), 1);
    }
}
