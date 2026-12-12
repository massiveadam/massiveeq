//! The real-time engine the Shizuku service runs: 16-bit loopback capture in,
//! the shared `AudioEngine` (crossfades, limiter) in the middle, float out.

use crate::ir::{IrError, read_decoded_ir, resample_and_deinterleave};
use massiveeq_core::{Channel, ChannelSelection, ProfileDocument, parse_text, validate_impulse};
use massiveeq_dsp::{
    AudioEngine, BiquadCoefficients, CompileError, CompileOptions, CompiledProfile,
    ConvolutionKernel, LatestProcessor, MatrixRoute, ProfileProcessor, compile_bypass_with_gain,
    compile_profile, design_graphic_eq, perceived_output_level_db,
    tone::{Generator, Shared, ToneSettings},
    widen_input,
};
use rtrb::{Consumer, RingBuffer};
use std::{
    cell::UnsafeCell,
    f64::consts::PI,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("{0}")]
    Compile(#[from] CompileError),
    #[error("{0}")]
    Process(#[from] massiveeq_dsp::ProcessError),
    #[error("{0}")]
    Ir(#[from] IrError),
    #[error("profile has errors: {0}")]
    Profile(String),
    #[error("audio engine is already processing on another thread")]
    Busy,
    #[error("This profile needs {0} input channels; Android plays stereo only.")]
    NotStereo(u32),
}

/// What to play.
pub enum Program<'a> {
    /// No processing at all.
    Off,
    Profile {
        text: &'a str,
        /// Directory containing pre-decoded raw-float impulse responses under `assets/`.
        profile_dir: PathBuf,
        trim_db: f64,
        /// Filters off, at the profile's level (the desktop FILTERS bypass).
        bypassed: bool,
    },
}

struct Control {
    updates: Arc<LatestProcessor>,
    retired: Consumer<Box<ProfileProcessor>>,
    latency_frames: u32,
}

pub struct Engine {
    sample_rate: u32,
    quantum: u32,
    channels: u32,
    control: Mutex<Control>,
    processing: AtomicBool,
    audio: UnsafeCell<AudioSide>,
    /// The listening tone, mixed in before the EQ as on the desktop.
    tone: Shared,
    /// Milliseconds after `epoch` when the tone stops unless renewed, so it
    /// cannot outlive an editor that crashed or went away.
    tone_deadline: AtomicU64,
    epoch: Instant,
}

/// A tone stops unless the editor renews it within this time.
pub const TONE_KEEPALIVE: Duration = Duration::from_secs(5);

struct AudioSide {
    engine: AudioEngine,
    input: Vec<f32>,
    generator: Generator,
    tone: Vec<f32>,
}

struct ProcessGuard<'a>(&'a AtomicBool);

impl Drop for ProcessGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

// SAFETY: `audio` is guarded by the atomic `processing` in-use flag so at most
// one thread accesses it at a time; `control` is behind a mutex.
unsafe impl Sync for Engine {}

impl Engine {
    pub fn new(sample_rate: u32, quantum: u32) -> Result<Self, EngineError> {
        let channels = 2;
        let initial = compile_bypass_with_gain(sample_rate, quantum, channels, 0.0);
        let updates = Arc::new(LatestProcessor::default());
        let (retire_producer, retired) = RingBuffer::new(8);
        let engine = AudioEngine::new(
            Box::new(ProfileProcessor::new(&initial)?),
            updates.clone(),
            retire_producer,
            Arc::new(AtomicU32::new(sample_rate)),
            sample_rate,
        )
        .install_before_render();
        let capacity = quantum as usize * massiveeq_dsp::RATE_HEADROOM * channels as usize;
        Ok(Self {
            sample_rate,
            quantum,
            channels,
            control: Mutex::new(Control {
                updates,
                retired,
                latency_frames: 0,
            }),
            processing: AtomicBool::new(false),
            audio: UnsafeCell::new(AudioSide {
                engine,
                input: vec![0.0; capacity],
                generator: Generator::new(sample_rate),
                tone: vec![0.0; capacity],
            }),
            tone: {
                let tone = Shared::new(ToneSettings {
                    signal: massiveeq_dsp::tone::Signal::Sine,
                    band: massiveeq_dsp::tone::Band::Full,
                    ears: massiveeq_dsp::tone::Ears::Both,
                    frequency: 1_000.0,
                    level_db: massiveeq_dsp::tone::MIN_LEVEL_DB,
                    sweep: None,
                });
                tone.muted.store(true, Ordering::Relaxed);
                tone
            },
            tone_deadline: AtomicU64::new(0),
            epoch: Instant::now(),
        })
    }

    /// Control thread: play, update or renew the tone, or with `None` fade it
    /// out. A tone fades out by itself unless renewed within
    /// [`TONE_KEEPALIVE`].
    pub fn set_tone(&self, settings: Option<ToneSettings>) {
        match settings {
            Some(settings) => {
                self.tone.store(settings.clamped());
                let deadline = self.epoch.elapsed() + TONE_KEEPALIVE;
                self.tone_deadline
                    .store(deadline.as_millis() as u64, Ordering::Relaxed);
                self.tone.muted.store(false, Ordering::Release);
            }
            None => self.tone.muted.store(true, Ordering::Release),
        }
    }

    /// Control thread: compile `program` and crossfade to it.
    pub fn load(&self, program: Program<'_>) -> Result<(), EngineError> {
        let compiled = self.compile(program)?;
        // The audio thread only has stereo in and out. A chain for other channel
        // counts (a 7.1 HeSuVi IR takes 8 inputs) could never play.
        if compiled.input_channels != self.channels || compiled.output_channels != self.channels {
            return Err(EngineError::NotStereo(compiled.input_channels));
        }
        let processor = Box::new(ProfileProcessor::new(&compiled)?);
        let mut control = self.control.lock().unwrap_or_else(|e| e.into_inner());
        while control.retired.pop().is_ok() {}
        control.latency_frames = compiled.latency_frames;
        control.updates.publish(processor);
        Ok(())
    }

    pub fn latency_frames(&self) -> u32 {
        self.control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .latency_frames
    }

    fn compile(&self, program: Program<'_>) -> Result<CompiledProfile, EngineError> {
        match program {
            Program::Off => Ok(compile_bypass_with_gain(
                self.sample_rate,
                self.quantum,
                self.channels,
                0.0,
            )),
            Program::Profile {
                text,
                profile_dir,
                trim_db,
                bypassed,
            } => {
                let mut document = parse_text("", text);
                if !document.is_activatable() {
                    let message = document
                        .diagnostics
                        .iter()
                        .map(|d| format!("line {}: {}", d.line, d.message))
                        .collect::<Vec<_>>()
                        .join("; ");
                    return Err(EngineError::Profile(message));
                }
                massiveeq_core::fit_to_sample_rate(&mut document, self.sample_rate as f64);
                let options = CompileOptions {
                    sample_rate: self.sample_rate,
                    quantum: self.quantum,
                    output_channels: self.channels,
                    manual_trim_db: trim_db,
                    profile_dir,
                };
                // Only delegate to massiveeq_dsp::compile_profile when there are no
                // convolutions so the engine process never invokes libsndfile.
                let active = if document.convolutions.is_empty() {
                    compile_profile(&document, &options)?
                } else {
                    compile_with_decoded_irs(&document, &options)?
                };
                if !bypassed {
                    return Ok(active);
                }
                // Same as the desktop: Filters Off keeps the profile's
                // clipping-safe perceived level and latency.
                let mut dry = compile_bypass_with_gain(
                    active.sample_rate,
                    active.quantum,
                    active.output_channels,
                    perceived_output_level_db(&active).min(0.0),
                );
                widen_input(&mut dry, active.input_channels)?;
                dry.latency_frames = active.latency_frames;
                Ok(dry)
            }
        }
    }

    /// Audio thread only. Converts interleaved stereo 16-bit `input` to
    /// float, processes it, and writes interleaved float to `output`.
    /// Returns the samples written, or `Err(EngineError::Busy)` (failing closed
    /// with zeroed output) if another thread is concurrently inside `process`.
    /// Allocation-free.
    pub fn process(&self, input: &[i16], output: &mut [f32]) -> Result<usize, EngineError> {
        if self
            .processing
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            output.fill(0.0);
            return Err(EngineError::Busy);
        }
        let _guard = ProcessGuard(&self.processing);
        // SAFETY: `ProcessGuard` enforces exclusive access to `self.audio`.
        let audio = unsafe { &mut *self.audio.get() };
        let samples = input.len().min(audio.input.len()).min(output.len());
        let samples = samples - samples % self.channels as usize;
        for (target, source) in audio.input[..samples].iter_mut().zip(input) {
            *target = *source as f32 * (1.0 / 32768.0);
        }
        let muted = self.tone.muted.load(Ordering::Acquire)
            || self.epoch.elapsed().as_millis() as u64 > self.tone_deadline.load(Ordering::Relaxed);
        if !muted || audio.generator.audible() {
            let tone = &mut audio.tone[..samples];
            audio
                .generator
                .fill(self.tone.load(), self.tone.sweep(), muted, tone);
            for (sample, tone) in audio.input[..samples].iter_mut().zip(tone.iter()) {
                *sample += tone;
            }
        }
        let processed = audio.engine.process(&audio.input[..samples]);
        let written = processed.len().min(output.len());
        output[..written].copy_from_slice(&processed[..written]);
        Ok(written)
    }
}

fn compile_with_decoded_irs(
    profile: &ProfileDocument,
    options: &CompileOptions,
) -> Result<CompiledProfile, EngineError> {
    if !profile.is_activatable() {
        return Err(CompileError::ParserErrors.into());
    }
    if !(8_000..=384_000).contains(&options.sample_rate) {
        return Err(CompileError::InvalidSampleRate(options.sample_rate).into());
    }
    if options.quantum == 0 || options.quantum > 65_536 {
        return Err(CompileError::InvalidQuantum(options.quantum).into());
    }
    if !matches!(options.output_channels, 1 | 2) {
        return Err(CompileError::UnsupportedChannels(options.output_channels).into());
    }
    if options.output_channels == 1 && has_per_ear_content(profile) {
        return Err(CompileError::PerEarOnMono.into());
    }

    let profile_root = if options.profile_dir.exists() {
        fs::canonicalize(&options.profile_dir).unwrap_or_else(|_| options.profile_dir.clone())
    } else {
        options.profile_dir.clone()
    };
    let mut impulses = Vec::with_capacity(profile.convolutions.len());
    for convolution in &profile.convolutions {
        let asset_path = resolve_asset(&profile_root, &convolution.path)?;
        let decoded = read_decoded_ir(&asset_path)?;
        let planar = resample_and_deinterleave(&decoded, options.sample_rate)?;
        let layout = validate_impulse(
            planar.len(),
            convolution.channels,
            profile.convolutions.len(),
        )
        .map_err(CompileError::Layout)?;
        impulses.push((convolution, planar, layout));
    }
    let matrix = impulses.iter().find(|(_, _, layout)| layout.is_matrix());
    if matrix.is_some() && options.output_channels != 2 {
        return Err(CompileError::MatrixNeedsStereoOutput.into());
    }

    let mut compiled = compile_bypass_with_gain(
        options.sample_rate,
        options.quantum,
        options.output_channels,
        0.0,
    );
    let channel_ids: &[Channel] = if options.output_channels == 1 {
        &[Channel::Left]
    } else {
        &[Channel::Left, Channel::Right]
    };
    let mut source_preamps = Vec::with_capacity(channel_ids.len());
    for (output_index, channel) in channel_ids.iter().copied().enumerate() {
        let active_filters = profile.active_filters_for(channel);
        let biquads = active_filters
            .iter()
            .map(|filter| BiquadCoefficients::from_filter(filter, options.sample_rate as f64))
            .collect::<Result<Vec<_>, _>>()
            .map_err(CompileError::from)?;
        let peak_candidates = active_filters
            .iter()
            .flat_map(|filter| {
                let width = 2.0_f64.powf(1.0 / (8.0 * filter.q.max(0.01)));
                [
                    filter.frequency / width,
                    filter.frequency,
                    filter.frequency * width,
                ]
            })
            .filter(|frequency| {
                *frequency >= 20.0 && *frequency <= options.sample_rate as f64 * 0.499
            })
            .collect();
        let graphics = profile
            .graphic_eqs
            .iter()
            .filter(|equalizer| equalizer.channels.contains(channel))
            .collect::<Vec<_>>();
        let mut convolutions = Vec::new();
        if !graphics.is_empty() {
            let design =
                design_graphic_eq(&graphics, options.sample_rate).map_err(CompileError::from)?;
            convolutions.push(ConvolutionKernel {
                sample_rate: options.sample_rate,
                impulse: design.impulse,
                latency_frames: design.latency_frames,
            });
        }
        for (convolution, planar, _) in impulses.iter().filter(|(convolution, _, layout)| {
            !layout.is_matrix() && convolution.channels.contains(channel)
        }) {
            let ir_channel = match convolution.channels {
                ChannelSelection::All => output_index % planar.len(),
                ChannelSelection::Left | ChannelSelection::Right => 0,
            };
            convolutions.push(make_kernel(planar[ir_channel].clone(), options.sample_rate));
        }
        source_preamps.push(profile.preamp_for(channel));
        let target = &mut compiled.channels[output_index];
        target.gain_linear = 1.0;
        target.biquads = biquads;
        target.peak_candidates = peak_candidates;
        target.convolutions = convolutions;
    }

    let routes = matrix
        .map(|(_, planar, layout)| {
            layout
                .routes()
                .iter()
                .map(|route| MatrixRoute {
                    input: route.input,
                    output: route.output,
                    kernel: make_kernel(planar[route.ir_channel].clone(), options.sample_rate),
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let input_channels = matrix
        .and_then(|(_, _, layout)| layout.input_channels())
        .unwrap_or(options.output_channels);

    let gains = analyze_gains(
        &compiled,
        &routes,
        &source_preamps,
        options.sample_rate,
        options.manual_trim_db,
    )?;
    for (channel, source_preamp) in compiled.channels.iter_mut().zip(source_preamps) {
        channel.gain_linear = db_to_linear(source_preamp + gains.effective_gain_db) as f32;
    }
    let latency_frames = if routes.is_empty() {
        compiled
            .channels
            .iter()
            .map(|channel| {
                channel
                    .convolutions
                    .iter()
                    .map(|kernel| kernel.latency_frames)
                    .sum::<u32>()
            })
            .max()
            .unwrap_or_default()
    } else {
        routes
            .iter()
            .filter(|route| route.input == route.output)
            .map(|route| route.kernel.latency_frames)
            .max()
            .unwrap_or_default()
    };

    compiled.input_channels = input_channels;
    compiled.routes = routes;
    compiled.latency_frames = latency_frames;
    compiled.output_limit = true;
    compiled.analysis.match_gain_db = gains.match_gain_db;
    compiled.analysis.manual_trim_db = options.manual_trim_db;
    compiled.analysis.safety_attenuation_db = gains.safety_attenuation_db;
    compiled.analysis.effective_gain_db = gains.effective_gain_db;
    compiled.analysis.final_peak_db = gains.final_peak_db;
    compiled.analysis.headroom_limited = gains.safety_attenuation_db < -0.005;
    Ok(compiled)
}

fn make_kernel(impulse: Vec<f32>, sample_rate: u32) -> ConvolutionKernel {
    let inherent_latency = impulse
        .iter()
        .enumerate()
        .max_by(|(_, left), (_, right)| left.abs().total_cmp(&right.abs()))
        .map(|(index, _)| index as u32)
        .unwrap_or_default();
    ConvolutionKernel {
        sample_rate,
        impulse,
        latency_frames: inherent_latency,
    }
}

fn resolve_asset(profile_root: &Path, requested: &Path) -> Result<PathBuf, CompileError> {
    if requested.is_absolute() {
        return Err(CompileError::AssetOutsideProfile(requested.to_owned()));
    }
    let joined = profile_root.join(requested);
    if !joined.exists() {
        return Err(CompileError::MissingAsset(joined));
    }
    let canonical = fs::canonicalize(&joined).map_err(|_| CompileError::MissingAsset(joined))?;
    if !canonical.starts_with(profile_root) {
        return Err(CompileError::AssetOutsideProfile(canonical));
    }
    Ok(canonical)
}

fn has_per_ear_content(profile: &ProfileDocument) -> bool {
    profile
        .preamps
        .iter()
        .any(|value| value.channels != ChannelSelection::All)
        || profile
            .filters
            .iter()
            .any(|value| value.channels != ChannelSelection::All)
        || profile
            .graphic_eqs
            .iter()
            .any(|value| value.channels != ChannelSelection::All)
        || profile
            .convolutions
            .iter()
            .any(|value| value.channels != ChannelSelection::All)
}

struct GainSummary {
    match_gain_db: f64,
    safety_attenuation_db: f64,
    effective_gain_db: f64,
    final_peak_db: f64,
}

struct FirTransfer {
    values: Vec<(f64, f64)>,
    fft_len: usize,
    sample_rate: f64,
}

impl FirTransfer {
    fn new(kernel: &ConvolutionKernel, sample_rate: u32) -> Self {
        let fft_len = (kernel.impulse.len().saturating_mul(2))
            .max(sample_rate as usize * 2)
            .next_power_of_two();
        let grid = kernel.transfer_grid(fft_len);
        let actual_len = grid.len();
        let values = grid.into_iter().map(|z| (z.re, z.im)).collect();
        Self {
            values,
            fft_len: actual_len,
            sample_rate: sample_rate as f64,
        }
    }

    fn at(&self, frequency: f64) -> (f64, f64) {
        let position = frequency * self.fft_len as f64 / self.sample_rate;
        let lower = position.floor() as usize;
        let upper = (lower + 1).min(self.fft_len / 2);
        let amount = position - lower as f64;
        let a = self.values[lower];
        let b = self.values[upper];
        (
            a.0 * (1.0 - amount) + b.0 * amount,
            a.1 * (1.0 - amount) + b.1 * amount,
        )
    }
}

#[inline]
fn c_mul(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

#[inline]
fn c_div(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let denom = b.0 * b.0 + b.1 * b.1;
    (
        (a.0 * b.0 + a.1 * b.1) / denom,
        (a.1 * b.0 - a.0 * b.1) / denom,
    )
}

#[inline]
fn c_norm_sqr(a: (f64, f64)) -> f64 {
    a.0 * a.0 + a.1 * a.1
}

#[inline]
fn c_norm(a: (f64, f64)) -> f64 {
    a.0.hypot(a.1)
}

/// Computes the same BS.1770 loudness match and peak safety headroom as
/// `massiveeq_dsp::compile_profile` using decoded convolution kernels.
fn analyze_gains(
    compiled: &CompiledProfile,
    routes: &[MatrixRoute],
    source_preamps: &[f64],
    sample_rate: u32,
    manual_trim_db: f64,
) -> Result<GainSummary, CompileError> {
    let channels = &compiled.channels;
    let firs: Vec<Vec<FirTransfer>> = channels
        .iter()
        .map(|channel| {
            channel
                .convolutions
                .iter()
                .map(|kernel| FirTransfer::new(kernel, sample_rate))
                .collect()
        })
        .collect();
    let stereo_paths: Option<Vec<Vec<FirTransfer>>> = (!routes.is_empty()).then(|| {
        (0..channels.len())
            .map(|output| {
                routes
                    .iter()
                    .filter(|route| route.output == output && route.input < 2)
                    .map(|route| FirTransfer::new(&route.kernel, sample_rate))
                    .collect()
            })
            .collect()
    });

    let max_frequency = 20_000.0_f64.min(sample_rate as f64 * 0.499);
    let mut energy_frequencies = log_grid(20.0, max_frequency, 16_384);
    for channel in channels {
        energy_frequencies.extend(channel.peak_candidates.iter().copied());
    }
    energy_frequencies.sort_by(f64::total_cmp);
    energy_frequencies.dedup_by(|left, right| (*left - *right).abs() < 1e-9);

    let transfer = |channel_index: usize, frequency: f64| -> (f64, f64) {
        let channel = &channels[channel_index];
        let mut response = (db_to_linear(source_preamps[channel_index]), 0.0);
        for coefficients in &channel.biquads {
            let z = coefficients.transfer(frequency, sample_rate as f64);
            response = c_mul(response, (z.re, z.im));
        }
        for fir in &firs[channel_index] {
            response = c_mul(response, fir.at(frequency));
        }
        response
    };
    let power = |channel_index: usize, frequency: f64| -> f64 {
        let paths = stereo_paths.as_ref().map_or(1.0, |paths| {
            paths[channel_index]
                .iter()
                .map(|fir| c_norm_sqr(fir.at(frequency)))
                .sum()
        });
        c_norm_sqr(transfer(channel_index, frequency)) * paths
    };
    let magnitude = |channel_index: usize, frequency: f64| -> f64 {
        let paths = stereo_paths.as_ref().map_or(1.0, |paths| {
            paths[channel_index]
                .iter()
                .map(|fir| c_norm(fir.at(frequency)))
                .sum()
        });
        c_norm(transfer(channel_index, frequency)) * paths
    };

    let mut bypass_energy = 0.0;
    let mut profile_energy = 0.0;
    let mut previous_log = None;
    for frequency in &energy_frequencies {
        let log_frequency = frequency.ln();
        let width = previous_log
            .map(|value| log_frequency - value)
            .unwrap_or(0.0);
        previous_log = Some(log_frequency);
        let weight = k_weight_power(*frequency, sample_rate as f64) * width;
        bypass_energy += weight * channels.len() as f64;
        profile_energy += (0..channels.len())
            .map(|channel| power(channel, *frequency) * weight)
            .sum::<f64>();
    }
    if !bypass_energy.is_finite() || !profile_energy.is_finite() || profile_energy <= 0.0 {
        return Err(CompileError::NonFiniteResponse);
    }
    let match_gain_db = -10.0 * (profile_energy / bypass_energy).log10();

    let mut peak = f64::NEG_INFINITY;
    for channel_index in 0..channels.len() {
        for frequency in &energy_frequencies {
            peak = peak.max(linear_to_db(magnitude(channel_index, *frequency)));
        }
    }
    for channel_index in 0..channels.len() {
        let coarse = log_grid(20.0, max_frequency, 8_192);
        for window in coarse.windows(3) {
            let center = linear_to_db(magnitude(channel_index, window[1]));
            if center >= linear_to_db(magnitude(channel_index, window[0]))
                && center >= linear_to_db(magnitude(channel_index, window[2]))
            {
                peak = peak.max(refine_peak(window[0], window[2], |frequency| {
                    linear_to_db(magnitude(channel_index, frequency))
                }));
            }
        }
    }

    let safety_attenuation_db = (-1.0 - peak - match_gain_db - manual_trim_db).min(0.0);
    let effective_gain_db = match_gain_db + manual_trim_db + safety_attenuation_db;
    let final_peak_db = peak + effective_gain_db;
    if ![
        match_gain_db,
        safety_attenuation_db,
        effective_gain_db,
        final_peak_db,
    ]
    .into_iter()
    .all(f64::is_finite)
    {
        return Err(CompileError::NonFiniteResponse);
    }
    Ok(GainSummary {
        match_gain_db,
        safety_attenuation_db,
        effective_gain_db,
        final_peak_db,
    })
}

fn refine_peak(mut low: f64, mut high: f64, value: impl Fn(f64) -> f64) -> f64 {
    let ratio = (5.0_f64.sqrt() - 1.0) * 0.5;
    let mut left = (low.ln() + (1.0 - ratio) * (high.ln() - low.ln())).exp();
    let mut right = (low.ln() + ratio * (high.ln() - low.ln())).exp();
    let mut left_value = value(left);
    let mut right_value = value(right);
    for _ in 0..48 {
        if left_value < right_value {
            low = left;
            left = right;
            left_value = right_value;
            right = (low.ln() + ratio * (high.ln() - low.ln())).exp();
            right_value = value(right);
        } else {
            high = right;
            right = left;
            right_value = left_value;
            left = (low.ln() + (1.0 - ratio) * (high.ln() - low.ln())).exp();
            left_value = value(left);
        }
    }
    left_value.max(right_value)
}

fn log_grid(low: f64, high: f64, count: usize) -> Vec<f64> {
    (0..count)
        .map(|index| low * (high / low).powf(index as f64 / (count - 1) as f64))
        .collect()
}

fn k_weight_power(frequency: f64, sample_rate: f64) -> f64 {
    let (shelf_b, shelf_a, rlb_b, rlb_a) = bs1770_k_weighting_coefficients(sample_rate);
    c_norm_sqr(c_mul(
        normalized_transfer(frequency, sample_rate, shelf_b, shelf_a),
        normalized_transfer(frequency, sample_rate, rlb_b, rlb_a),
    ))
}

fn bs1770_k_weighting_coefficients(sample_rate: f64) -> ([f64; 3], [f64; 3], [f64; 3], [f64; 3]) {
    const SHELF_F0: f64 = 1_681.974_450_955_533;
    const SHELF_GAIN_DB: f64 = 3.999_843_853_973_347;
    const SHELF_Q: f64 = 0.707_175_236_955_419_6;
    const SHELF_VB_EXPONENT: f64 = 0.499_666_774_154_541_6;
    const RLB_F0: f64 = 38.135_470_876_024_44;
    const RLB_Q: f64 = 0.500_327_037_323_877_3;

    let k = (PI * SHELF_F0 / sample_rate).tan();
    let vh = 10.0_f64.powf(SHELF_GAIN_DB / 20.0);
    let vb = vh.powf(SHELF_VB_EXPONENT);
    let a0 = 1.0 + k / SHELF_Q + k * k;
    let shelf_b = [
        (vh + vb * k / SHELF_Q + k * k) / a0,
        2.0 * (k * k - vh) / a0,
        (vh - vb * k / SHELF_Q + k * k) / a0,
    ];
    let shelf_a = [
        1.0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / SHELF_Q + k * k) / a0,
    ];

    let k = (PI * RLB_F0 / sample_rate).tan();
    let a0 = 1.0 + k / RLB_Q + k * k;
    let rlb_b = [1.0, -2.0, 1.0];
    let rlb_a = [
        1.0,
        2.0 * (k * k - 1.0) / a0,
        (1.0 - k / RLB_Q + k * k) / a0,
    ];
    (shelf_b, shelf_a, rlb_b, rlb_a)
}

fn normalized_transfer(f: f64, rate: f64, b: [f64; 3], a: [f64; 3]) -> (f64, f64) {
    let angle = -2.0 * PI * f / rate;
    let z1 = (angle.cos(), angle.sin());
    let z2 = c_mul(z1, z1);
    let num = (b[0] + b[1] * z1.0 + b[2] * z2.0, b[1] * z1.1 + b[2] * z2.1);
    let den = (a[0] + a[1] * z1.0 + a[2] * z2.0, a[1] * z1.1 + a[2] * z2.1);
    c_div(num, den)
}

fn db_to_linear(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

fn linear_to_db(value: f64) -> f64 {
    20.0 * value.max(1e-30).log10()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::decode_ir_to_file;

    fn run(engine: &Engine, input: &[i16], blocks: usize) -> Vec<f32> {
        let mut output = vec![0.0; input.len()];
        let mut last = Vec::new();
        for _ in 0..blocks {
            let written = engine.process(input, &mut output).unwrap();
            last = output[..written].to_vec();
        }
        last
    }

    fn make_wav(sample_rate: u32, channels: u16, frames: &[f32]) -> Vec<u8> {
        let data_bytes = (frames.len() * 4) as u32;
        let riff_size = 36 + data_bytes;
        let byte_rate = sample_rate * u32::from(channels) * 4;
        let block_align = channels * 4;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&block_align.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in frames {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[test]
    fn off_passes_audio_through_unchanged() {
        let engine = Engine::new(48_000, 256).unwrap();
        let input = vec![8192_i16; 512];
        let output = run(&engine, &input, 2);
        assert!(output.iter().all(|sample| (*sample - 0.25).abs() < 1e-6));
    }

    fn tone(ears: massiveeq_dsp::tone::Ears) -> ToneSettings {
        ToneSettings {
            signal: massiveeq_dsp::tone::Signal::Sine,
            band: massiveeq_dsp::tone::Band::Full,
            ears,
            frequency: 1_000.0,
            level_db: -20.0,
            sweep: None,
        }
    }

    fn peak(samples: &[f32], channel: usize) -> f32 {
        samples
            .iter()
            .skip(channel)
            .step_by(2)
            .fold(0.0, |peak, sample| peak.max(sample.abs()))
    }

    #[test]
    fn the_tone_mixes_into_the_chosen_ear_and_fades_out() {
        let engine = Engine::new(48_000, 256).unwrap();
        let silence = vec![0_i16; 512];
        assert_eq!(peak(&run(&engine, &silence, 4), 0), 0.0);

        engine.set_tone(Some(tone(massiveeq_dsp::tone::Ears::Right)));
        let playing = run(&engine, &silence, 40);
        let level = 10.0_f32.powf(-20.0 / 20.0);
        assert!(
            (peak(&playing, 1) - level).abs() < 0.01,
            "{}",
            peak(&playing, 1)
        );
        assert_eq!(peak(&playing, 0), 0.0);

        engine.set_tone(None);
        assert!(peak(&run(&engine, &silence, 40), 1) < 1e-4);
    }

    #[test]
    fn the_tone_is_capped_and_stops_without_renewal() {
        let engine = Engine::new(48_000, 256).unwrap();
        let silence = vec![0_i16; 512];
        engine.set_tone(Some(ToneSettings {
            level_db: 0.0,
            ..tone(massiveeq_dsp::tone::Ears::Both)
        }));
        let ceiling = 10.0_f32.powf(massiveeq_dsp::tone::MAX_LEVEL_DB / 20.0);
        assert!(peak(&run(&engine, &silence, 40), 0) <= ceiling + 1e-6);

        // As if the editor stopped renewing it a keepalive ago.
        engine.tone_deadline.store(0, Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(2));
        assert!(peak(&run(&engine, &silence, 40), 0) < 1e-4);
    }

    #[test]
    fn first_block_retains_trim_above_nyquist() {
        let engine = Engine::new(48000, 512).unwrap();
        engine
            .load(Program::Profile {
                text: "Filter 1: ON PK Fc 26000 Hz Gain 4 dB Q 1",
                profile_dir: std::env::temp_dir(),
                trim_db: -24.,
                bypassed: false,
            })
            .unwrap();
        assert!(
            run(&engine, &[16384; 1024], 1)
                .iter()
                .all(|x| (*x - 0.031548).abs() < 1e-5)
        );
    }
    #[test]
    fn a_loaded_profile_matches_the_desktop_compile() {
        let engine = Engine::new(48_000, 256).unwrap();
        let text = "Preamp: -6 dB\n";
        engine
            .load(Program::Profile {
                text,
                profile_dir: std::env::temp_dir(),
                trim_db: 0.0,
                bypassed: false,
            })
            .unwrap();
        let input = vec![8192_i16; 512];
        // Let the 8 ms crossfade finish.
        let output = run(&engine, &input, 8);
        let desktop = compile_profile(
            &parse_text("", text),
            &CompileOptions::stereo(48_000, 256, std::env::temp_dir()),
        )
        .unwrap();
        let expected = 0.25 * desktop.channels[0].gain_linear;
        assert!(
            output
                .iter()
                .all(|sample| (*sample - expected).abs() < 1e-5),
            "{} vs {expected}",
            output[0]
        );
    }

    #[test]
    fn invalid_profiles_are_rejected_and_keep_the_current_chain() {
        let engine = Engine::new(48_000, 256).unwrap();
        let error = engine.load(Program::Profile {
            text: "Filter 1: ON PK Fc banana",
            profile_dir: std::env::temp_dir(),
            trim_db: 0.0,
            bypassed: false,
        });
        assert!(error.is_err());
        let output = run(&engine, &vec![8192_i16; 512], 2);
        assert!(output.iter().all(|sample| (*sample - 0.25).abs() < 1e-6));
    }

    #[test]
    fn process_fails_closed_when_already_in_use() {
        let engine = Engine::new(48_000, 256).unwrap();
        engine.processing.store(true, Ordering::Release);
        let input = vec![8192_i16; 512];
        let mut output = vec![1.0_f32; 512];
        let result = engine.process(&input, &mut output);
        assert!(matches!(result, Err(EngineError::Busy)));
        assert!(output.iter().all(|sample| *sample == 0.0));
        engine.processing.store(false, Ordering::Release);
        let written = engine.process(&input, &mut output).unwrap();
        assert_eq!(written, 512);
    }

    #[test]
    fn decoded_convolution_matches_desktop_compile_and_rejects_raw_wav() {
        let wav_dir = tempfile::tempdir().unwrap();
        let decoded_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(wav_dir.path().join("assets")).unwrap();
        fs::create_dir_all(decoded_dir.path().join("assets")).unwrap();

        // Stereo IR with peak at frame 2 so latency is non-zero.
        let mut ir_samples = vec![0.0_f32; 16 * 2];
        ir_samples[4] = 0.8;
        ir_samples[5] = 0.6;
        ir_samples[6] = -0.2;
        ir_samples[7] = 0.15;
        let wav_path = wav_dir.path().join("assets/test.wav");
        fs::write(&wav_path, make_wav(44_100, 2, &ir_samples)).unwrap();

        let decoded_path = decoded_dir.path().join("assets/test.wav");
        decode_ir_to_file(&wav_path, &decoded_path).unwrap();

        let text = "Preamp: -2 dB\nFilter 1: ON PK Fc 1000 Hz Gain 3 dB Q 1.4\nConvolution: assets/test.wav\n";

        // Engine must reject the raw WAV directory (never calls libsndfile).
        let engine = Engine::new(48_000, 256).unwrap();
        assert!(
            engine
                .load(Program::Profile {
                    text,
                    profile_dir: wav_dir.path().to_path_buf(),
                    trim_db: -1.5,
                    bypassed: false,
                })
                .is_err()
        );

        // Decoded IR directory compiles identically to massiveeq_dsp::compile_profile.
        let desktop = compile_profile(
            &parse_text("", text),
            &CompileOptions {
                sample_rate: 48_000,
                quantum: 256,
                output_channels: 2,
                manual_trim_db: -1.5,
                profile_dir: wav_dir.path().to_path_buf(),
            },
        )
        .unwrap();
        let decoded_compiled = compile_with_decoded_irs(
            &parse_text("", text),
            &CompileOptions {
                sample_rate: 48_000,
                quantum: 256,
                output_channels: 2,
                manual_trim_db: -1.5,
                profile_dir: decoded_dir.path().to_path_buf(),
            },
        )
        .unwrap();

        assert_eq!(decoded_compiled.latency_frames, desktop.latency_frames);
        for (a, b) in decoded_compiled.channels.iter().zip(&desktop.channels) {
            assert!(
                (a.gain_linear - b.gain_linear).abs() < 1e-5,
                "{} vs {}",
                a.gain_linear,
                b.gain_linear
            );
        }
        assert!(
            (perceived_output_level_db(&decoded_compiled) - perceived_output_level_db(&desktop))
                .abs()
                < 1e-4
        );

        // Also test loading through Engine and processing impulse response.
        engine
            .load(Program::Profile {
                text,
                profile_dir: decoded_dir.path().to_path_buf(),
                trim_db: -1.5,
                bypassed: false,
            })
            .unwrap();
        assert_eq!(engine.latency_frames(), desktop.latency_frames);
        let silence = vec![0i16; 512];
        let _ = run(&engine, &silence, 8);
        let mut impulse = vec![0i16; 512];
        impulse[0] = 8192;
        impulse[1] = -8192;
        let android_out = run(&engine, &impulse, 1);

        let mut desktop_proc = ProfileProcessor::new(&desktop).unwrap();
        let mut left_in = vec![0.0f32; 256];
        let mut right_in = vec![0.0f32; 256];
        left_in[0] = 0.25;
        right_in[0] = -0.25;
        let mut left_out = vec![0.0f32; 256];
        let mut right_out = vec![0.0f32; 256];
        desktop_proc
            .process_planar(&[&left_in, &right_in], &mut [&mut left_out, &mut right_out])
            .unwrap();
        for i in 0..256 {
            assert!(
                (android_out[2 * i] - left_out[i]).abs() < 1e-4,
                "L[{i}]: {} vs {}",
                android_out[2 * i],
                left_out[i]
            );
            assert!(
                (android_out[2 * i + 1] - right_out[i]).abs() < 1e-4,
                "R[{i}]: {} vs {}",
                android_out[2 * i + 1],
                right_out[i]
            );
        }
    }

    #[test]
    fn surround_ir_profiles_are_rejected_and_keep_the_current_chain() {
        let wav_dir = tempfile::tempdir().unwrap();
        let decoded_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(wav_dir.path().join("assets")).unwrap();
        fs::create_dir_all(decoded_dir.path().join("assets")).unwrap();
        // A 14-channel HeSuVi IR folds 7.1 (8 inputs) into two ears.
        let wav_path = wav_dir.path().join("assets/hesuvi.wav");
        fs::write(&wav_path, make_wav(48_000, 14, &[0.5; 8 * 14])).unwrap();
        decode_ir_to_file(&wav_path, &decoded_dir.path().join("assets/hesuvi.wav")).unwrap();

        let engine = Engine::new(48_000, 256).unwrap();
        for bypassed in [false, true] {
            let error = engine.load(Program::Profile {
                text: "Convolution: assets/hesuvi.wav\n",
                profile_dir: decoded_dir.path().to_path_buf(),
                trim_db: 0.0,
                bypassed,
            });
            assert!(matches!(error, Err(EngineError::NotStereo(8))), "{error:?}");
        }
        let output = run(&engine, &vec![8192_i16; 512], 8);
        assert!(output.iter().all(|sample| (*sample - 0.25).abs() < 1e-6));
    }

    #[test]
    fn decoded_true_stereo_convolution_matches_desktop_compile() {
        let wav_dir = tempfile::tempdir().unwrap();
        let decoded_dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(wav_dir.path().join("assets")).unwrap();
        fs::create_dir_all(decoded_dir.path().join("assets")).unwrap();

        let mut ir_samples = vec![0.0_f32; 8 * 4];
        ir_samples[0] = 0.7; // L->L
        ir_samples[1] = 0.1; // L->R
        ir_samples[2] = 0.15; // R->L
        ir_samples[3] = 0.65; // R->R
        let wav_path = wav_dir.path().join("assets/ts.wav");
        fs::write(&wav_path, make_wav(48_000, 4, &ir_samples)).unwrap();
        decode_ir_to_file(&wav_path, &decoded_dir.path().join("assets/ts.wav")).unwrap();

        let text = "Convolution: assets/ts.wav\n";
        let desktop = compile_profile(
            &parse_text("", text),
            &CompileOptions::stereo(48_000, 256, wav_dir.path()),
        )
        .unwrap();
        let decoded = compile_with_decoded_irs(
            &parse_text("", text),
            &CompileOptions::stereo(48_000, 256, decoded_dir.path()),
        )
        .unwrap();
        assert_eq!(decoded.routes.len(), 4);
        assert_eq!(decoded.latency_frames, desktop.latency_frames);
        for (a, b) in decoded.channels.iter().zip(&desktop.channels) {
            assert!((a.gain_linear - b.gain_linear).abs() < 1e-5);
        }
    }
}
