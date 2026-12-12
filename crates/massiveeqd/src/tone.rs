//! A test tone played through an output's current EQ, for finding peaks and
//! dips on the listener's own ears.

use anyhow::{Context, Result};
use massiveeq_core::DeviceInfo;
use pipewire as pw;
use pw::{properties::properties, spa};
use spa::pod::Pod;
use std::{
    mem,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use massiveeq_dsp::tone::{Generator, Shared};
pub use massiveeq_dsp::tone::{MAX_LEVEL_DB, ToneSettings};

/// A tone stops unless the editor renews it within this time.
pub const KEEPALIVE: Duration = Duration::from_secs(5);

/// The one tone the service may be playing, shared outside the state lock.
pub type ToneSlot = Arc<tokio::sync::Mutex<Option<Tone>>>;

struct Lease {
    epoch: Instant,
    renewed: AtomicU64,
}
impl Lease {
    fn expired(&self) -> bool {
        let last = self.renewed.load(Ordering::Acquire);
        (self.epoch.elapsed().as_millis() as u64).saturating_sub(last)
            >= KEEPALIVE.as_millis() as u64
    }
}

#[test]
fn render_lease_expires_without_cleanup() {
    let lease = Lease {
        epoch: Instant::now() - KEEPALIVE,
        renewed: AtomicU64::new(0),
    };
    assert!(lease.expired());
    lease.renewed.store(5000, Ordering::Release);
    assert!(!lease.expired());
}

/// A playing tone. Dropping it, or not renewing it, stops playback.
pub struct Tone {
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<()>>>,
    pub device_key: String,
    lease: Arc<Lease>,
}

impl Tone {
    pub fn start(device: &DeviceInfo, sample_rate: u32, settings: ToneSettings) -> Result<Self> {
        let shared = Arc::new(Shared::new(settings.clamped()));
        let stop = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let lease = Arc::new(Lease {
            epoch: Instant::now(),
            renewed: AtomicU64::new(0),
        });
        let render_lease = lease.clone();
        let thread_shared = shared.clone();
        let thread_stop = stop.clone();
        let target = device.node_name.clone();
        let thread = thread::Builder::new()
            .name("massiveeq-tone".into())
            .spawn(move || {
                run(
                    target,
                    sample_rate,
                    thread_shared,
                    thread_stop,
                    render_lease,
                    started_tx,
                )
            })
            .context("failed to start the tone thread")?;
        match started_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Self {
                shared,
                stop,
                thread: Some(thread),
                device_key: device.key.as_storage_key(),
                lease,
            }),
            Ok(Err(message)) => {
                stop.store(true, Ordering::Release);
                let _ = thread.join();
                anyhow::bail!(message)
            }
            Err(_) => {
                stop.store(true, Ordering::Release);
                anyhow::bail!("the tone did not start within three seconds")
            }
        }
    }

    pub fn update(&mut self, settings: ToneSettings) {
        self.shared.store(settings.clamped());
        self.lease.renewed.store(
            self.lease.epoch.elapsed().as_millis() as u64,
            Ordering::Release,
        );
    }

    pub fn expired(&self) -> bool {
        self.lease.expired()
    }

    /// Fade out, then tear the stream down off the caller's thread.
    pub fn stop(mut self) {
        self.shared.muted.store(true, Ordering::Relaxed);
        let stop = self.stop.clone();
        let thread = self.thread.take();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            stop.store(true, Ordering::Release);
            if let Some(thread) = thread {
                let _ = thread.join();
            }
        });
    }
}

impl Drop for Tone {
    fn drop(&mut self) {
        if self.thread.is_some() {
            self.stop.store(true, Ordering::Release);
        }
    }
}

fn run(
    target: String,
    sample_rate: u32,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    lease: Arc<Lease>,
    started: mpsc::SyncSender<std::result::Result<(), String>>,
) -> Result<()> {
    let result = (|| -> Result<()> {
        pw::init();
        let mainloop = pw::main_loop::MainLoopRc::new(None)?;
        let context = pw::context::ContextRc::new(&mainloop, None)?;
        let core = context.connect_rc(None)?;
        // Aimed at the physical output, so the smart filter routes the tone
        // through the output's current EQ. The name keeps it out of the
        // service's own source-rate readout.
        let props = properties! {
            *pw::keys::NODE_NAME => "massiveeq.tone",
            *pw::keys::NODE_DESCRIPTION => "MassiveEQ test tone",
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Playback",
            *pw::keys::MEDIA_ROLE => "Production",
            *pw::keys::TARGET_OBJECT => target,
            *pw::keys::NODE_RATE => format!("1/{sample_rate}"),
            *pw::keys::AUDIO_CHANNELS => "2",
            "audio.position" => "FL,FR",
            "node.stream.restore-props" => "false",
        };
        let stream = pw::stream::StreamBox::new(&core, "MassiveEQ test tone", props)?;
        let generator = Generator::new(sample_rate);
        let _listener = stream
            .add_local_listener_with_user_data(generator)
            .process(move |stream, generator| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let requested = buffer.requested() as usize;
                let Some(data) = buffer.datas_mut().first_mut() else {
                    return;
                };
                let stride = mem::size_of::<f32>() * 2;
                let byte_len = {
                    let Some(bytes) = data.data() else {
                        return;
                    };
                    let byte_len = if requested == 0 {
                        bytes.len()
                    } else {
                        requested.saturating_mul(stride).min(bytes.len())
                    };
                    let byte_len = byte_len - byte_len % stride;
                    let Ok(samples) =
                        bytemuck::try_cast_slice_mut::<u8, f32>(&mut bytes[..byte_len])
                    else {
                        return;
                    };
                    if lease.expired() {
                        samples.fill(0.);
                    } else {
                        generator.fill(
                            shared.load(),
                            shared.sweep(),
                            shared.muted.load(Ordering::Relaxed),
                            samples,
                        );
                    }
                    byte_len
                };
                let chunk = data.chunk_mut();
                *chunk.offset_mut() = 0;
                *chunk.stride_mut() = stride as i32;
                *chunk.size_mut() = byte_len as u32;
            })
            .register()?;
        let format = stereo_format(sample_rate)?;
        let mut params = [Pod::from_bytes(&format).context("invalid tone format")?];
        stream.connect(
            spa::utils::Direction::Output,
            None,
            pw::stream::StreamFlags::AUTOCONNECT
                | pw::stream::StreamFlags::MAP_BUFFERS
                | pw::stream::StreamFlags::RT_PROCESS,
            &mut params,
        )?;
        let weak = mainloop.downgrade();
        let timer = mainloop.loop_().add_timer(move |_| {
            if stop.load(Ordering::Acquire)
                && let Some(mainloop) = weak.upgrade()
            {
                mainloop.quit();
            }
        });
        timer
            .update_timer(
                Some(Duration::from_millis(20)),
                Some(Duration::from_millis(20)),
            )
            .into_result()?;
        let _ = started.send(Ok(()));
        mainloop.run();
        Ok(())
    })();
    if let Err(error) = &result {
        let _ = started.send(Err(error.to_string()));
    }
    result
}

fn stereo_format(sample_rate: u32) -> Result<Vec<u8>> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(sample_rate);
    info.set_channels(2);
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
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
