use crate::{
    BiquadCoefficients, CompiledAnalysis, ConvolutionKernel,
    analysis::analyze_compiled,
    convolution::{MAX_IR_SAMPLES, load_ir_with_limit},
    design_graphic_eq,
};
use massiveeq_core::{Channel, ChannelSelection, ProfileDocument, validate_impulse};
use std::{
    fs,
    path::{Path, PathBuf},
};
use thiserror::Error;

#[derive(Debug, Clone)]
pub struct CompileOptions {
    pub sample_rate: u32,
    pub quantum: u32,
    pub output_channels: u32,
    pub manual_trim_db: f64,
    pub profile_dir: PathBuf,
}

impl CompileOptions {
    pub fn stereo(sample_rate: u32, quantum: u32, profile_dir: impl Into<PathBuf>) -> Self {
        Self {
            sample_rate,
            quantum,
            output_channels: 2,
            manual_trim_db: 0.0,
            profile_dir: profile_dir.into(),
        }
    }
}

#[derive(Debug, Error)]
pub enum CompileError {
    #[error("profile contains parser errors")]
    ParserErrors,
    #[error("per-ear profiles cannot be assigned to a mono output")]
    PerEarOnMono,
    #[error("unsupported output channel count {0}; MassiveEQ supports mono and stereo")]
    UnsupportedChannels(u32),
    #[error("{0}")]
    Layout(String),
    #[error("multichannel impulse responses need a stereo output")]
    MatrixNeedsStereoOutput,
    #[error("cannot feed a {profile}-channel profile from a {sink}-channel input")]
    UnsupportedInputWidth { profile: u32, sink: u32 },
    #[error("invalid sample rate {0}")]
    InvalidSampleRate(u32),
    #[error("invalid PipeWire quantum {0}")]
    InvalidQuantum(u32),
    #[error("{0}")]
    Filter(#[from] crate::biquad::BiquadError),
    #[error("{0}")]
    Graphic(#[from] crate::graphic::GraphicError),
    #[error("{0}")]
    Convolution(#[from] crate::convolution::IrError),
    #[error("convolution asset {0} does not exist")]
    MissingAsset(PathBuf),
    #[error("convolution asset escapes the profile directory: {0}")]
    AssetOutsideProfile(PathBuf),
    #[error("profile exceeds convolution limits")]
    ConvolutionLimit,
    #[error("compiled response contains a non-finite value")]
    NonFiniteResponse,
    #[error("comparison attenuation must be a finite value at or below 0 dB, got {0}")]
    InvalidComparisonAttenuation(f64),
}

#[derive(Debug, Clone)]
pub struct CompiledChannel {
    pub gain_linear: f32,
    pub biquads: Vec<BiquadCoefficients>,
    pub peak_candidates: Vec<f64>,
    pub convolutions: Vec<ConvolutionKernel>,
}

/// One input channel convolved into one output channel of a matrix IR.
#[derive(Debug, Clone)]
pub struct MatrixRoute {
    pub input: usize,
    pub output: usize,
    pub kernel: ConvolutionKernel,
}

#[derive(Debug, Clone)]
pub struct CompiledProfile {
    pub sample_rate: u32,
    pub quantum: u32,
    /// Channels the virtual sink takes in; wider than the output for surround.
    pub input_channels: u32,
    pub output_channels: u32,
    /// Gains folding the sink's channels into the profile's own inputs,
    /// indexed `[profile input][sink channel]`, when the sink is wider.
    pub downmix: Option<Vec<Vec<f32>>>,
    /// Matrix convolution from inputs to outputs. Empty means each input
    /// feeds the output channel of the same index.
    pub routes: Vec<MatrixRoute>,
    /// Per-output gain and filters, applied after any matrix convolution.
    pub channels: Vec<CompiledChannel>,
    pub analysis: CompiledAnalysis,
    pub latency_frames: u32,
    /// Catch sample peaks over -1 dBFS after all filtering and summing.
    /// Frequency-response headroom cannot bound transient peaks, particularly
    /// with convolution or surround downmixing. Enabled for processed profiles
    /// and held tone gain; plain bypass keeps its unmodified output.
    pub output_limit: bool,
}

pub fn compile_bypass(sample_rate: u32, quantum: u32, output_channels: u32) -> CompiledProfile {
    compile_bypass_with_gain(sample_rate, quantum, output_channels, 0.0)
}

pub fn compile_bypass_with_gain(
    sample_rate: u32,
    quantum: u32,
    output_channels: u32,
    gain_db: f64,
) -> CompiledProfile {
    let max_frequency = 20_000.0_f64.min(sample_rate as f64 * 0.499);
    let response = (0..512)
        .map(|index| crate::ResponsePoint {
            frequency: 20.0 * (max_frequency / 20.0).powf(index as f64 / 511.0),
            gain_db: 0.0,
        })
        .collect::<Vec<_>>();
    CompiledProfile {
        sample_rate,
        quantum,
        input_channels: output_channels,
        output_channels,
        downmix: None,
        routes: Vec::new(),
        channels: (0..output_channels)
            .map(|_| CompiledChannel {
                gain_linear: db_to_linear(gain_db) as f32,
                biquads: Vec::new(),
                peak_candidates: Vec::new(),
                convolutions: Vec::new(),
            })
            .collect(),
        analysis: CompiledAnalysis {
            channels: (0..output_channels)
                .map(|_| crate::ChannelResponse {
                    source_preamp_db: 0.0,
                    uncorrected_peak_db: 0.0,
                    response: response.clone(),
                })
                .collect(),
            match_gain_db: 0.0,
            manual_trim_db: 0.0,
            safety_attenuation_db: 0.0,
            effective_gain_db: gain_db,
            final_peak_db: gain_db,
            headroom_limited: false,
        },
        latency_frames: 0,
        output_limit: false,
    }
}

/// Adds only attenuation after a profile's own perceptual matching and safety
/// calculation. Comparison banks use this to bring every candidate down to a
/// shared safe loudness without allowing any candidate to exceed its normal
/// clipping-protected output.
pub fn attenuate_for_comparison(
    profile: &mut CompiledProfile,
    attenuation_db: f64,
) -> Result<(), CompileError> {
    if !attenuation_db.is_finite() || attenuation_db > 1e-9 {
        return Err(CompileError::InvalidComparisonAttenuation(attenuation_db));
    }
    let gain = db_to_linear(attenuation_db) as f32;
    for channel in &mut profile.channels {
        channel.gain_linear *= gain;
    }
    profile.analysis.effective_gain_db += attenuation_db;
    profile.analysis.final_peak_db += attenuation_db;
    Ok(())
}

/// Fixes a compiled profile's output gain at `gain_db` instead of its
/// perceptual match and safety. The tone generator holds the gain from when
/// the tone started, so changing one band changes only that band's level.
/// `headroom_db` is how far below full scale the test signal itself stays:
/// the gain still drops if the EQ peak would otherwise clip that signal.
pub fn hold_output_gain(
    profile: &mut CompiledProfile,
    gain_db: f64,
    headroom_db: f64,
) -> Result<(), CompileError> {
    if !gain_db.is_finite() || !headroom_db.is_finite() {
        return Err(CompileError::NonFiniteResponse);
    }
    let analysis = &mut profile.analysis;
    let peak = analysis.final_peak_db - analysis.effective_gain_db;
    let ceiling = -1.0 - peak + headroom_db.max(0.0);
    let effective = gain_db.min(ceiling);
    let change = db_to_linear(effective - analysis.effective_gain_db) as f32;
    for channel in &mut profile.channels {
        channel.gain_linear *= change;
    }
    profile.output_limit = true;
    analysis.safety_attenuation_db = effective - analysis.match_gain_db - analysis.manual_trim_db;
    analysis.effective_gain_db = effective;
    analysis.final_peak_db = peak + effective;
    analysis.headroom_limited = gain_db > ceiling + 0.005;
    Ok(())
}

pub fn perceived_output_level_db(profile: &CompiledProfile) -> f64 {
    profile.analysis.effective_gain_db - profile.analysis.match_gain_db
}

pub fn compile_profile(
    profile: &ProfileDocument,
    options: &CompileOptions,
) -> Result<CompiledProfile, CompileError> {
    if !profile.is_activatable() {
        return Err(CompileError::ParserErrors);
    }
    if !(8_000..=384_000).contains(&options.sample_rate) {
        return Err(CompileError::InvalidSampleRate(options.sample_rate));
    }
    if options.quantum == 0 || options.quantum > 65_536 {
        return Err(CompileError::InvalidQuantum(options.quantum));
    }
    if !matches!(options.output_channels, 1 | 2) {
        return Err(CompileError::UnsupportedChannels(options.output_channels));
    }
    if options.output_channels == 1 && has_per_ear_content(profile) {
        return Err(CompileError::PerEarOnMono);
    }

    let profile_root = if options.profile_dir.exists() {
        fs::canonicalize(&options.profile_dir).unwrap_or_else(|_| options.profile_dir.clone())
    } else {
        options.profile_dir.clone()
    };
    if profile.convolutions.len() > 4 {
        return Err(CompileError::ConvolutionLimit);
    }
    let mut remaining_samples = MAX_IR_SAMPLES;
    let mut impulses = Vec::with_capacity(profile.convolutions.len());
    for convolution in &profile.convolutions {
        let ir = load_ir_with_limit(
            &resolve_asset(&profile_root, &convolution.path)?,
            options.sample_rate,
            remaining_samples,
        )?;
        remaining_samples -= ir.channels.iter().map(Vec::len).sum::<usize>();
        let layout = validate_impulse(
            ir.channels.len(),
            convolution.channels,
            profile.convolutions.len(),
        )
        .map_err(CompileError::Layout)?;
        impulses.push((convolution, ir, layout));
    }
    let matrix = impulses.iter().find(|(_, _, layout)| layout.is_matrix());
    if matrix.is_some() && options.output_channels != 2 {
        return Err(CompileError::MatrixNeedsStereoOutput);
    }
    let channel_ids: &[Channel] = if options.output_channels == 1 {
        &[Channel::Left]
    } else {
        &[Channel::Left, Channel::Right]
    };
    let mut channels = Vec::with_capacity(channel_ids.len());
    let mut source_preamps = Vec::with_capacity(channel_ids.len());
    for (output_index, channel) in channel_ids.iter().copied().enumerate() {
        let active_filters = profile.active_filters_for(channel);
        let biquads = active_filters
            .iter()
            .map(|filter| BiquadCoefficients::from_filter(filter, options.sample_rate as f64))
            .collect::<Result<Vec<_>, _>>()?;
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
            let design = design_graphic_eq(&graphics, options.sample_rate)?;
            convolutions.push(ConvolutionKernel {
                sample_rate: options.sample_rate,
                impulse: design.impulse,
                // TwoStageFFTConvolver uses zero-latency partitioned overlap-add.
                latency_frames: design.latency_frames,
            });
        }
        for (convolution, ir, _) in impulses.iter().filter(|(convolution, _, layout)| {
            !layout.is_matrix() && convolution.channels.contains(channel)
        }) {
            let ir_channel = match convolution.channels {
                ChannelSelection::All => output_index % ir.channels.len(),
                ChannelSelection::Left | ChannelSelection::Right => 0,
            };
            convolutions.push(kernel(ir.channels[ir_channel].clone(), options));
        }
        source_preamps.push(profile.preamp_for(channel));
        channels.push(CompiledChannel {
            gain_linear: 1.0,
            biquads,
            peak_candidates,
            convolutions,
        });
    }

    let routes = matrix
        .map(|(_, ir, layout)| {
            layout
                .routes()
                .iter()
                .map(|route| MatrixRoute {
                    input: route.input,
                    output: route.output,
                    kernel: kernel(ir.channels[route.ir_channel].clone(), options),
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let input_channels = matrix
        .and_then(|(_, _, layout)| layout.input_channels())
        .unwrap_or(options.output_channels);

    let analysis = analyze_compiled(
        &channels,
        &routes,
        &source_preamps,
        options.sample_rate,
        options.manual_trim_db,
        profile.manual_preamp,
    )?;
    for (channel, source_preamp) in channels.iter_mut().zip(source_preamps) {
        channel.gain_linear = db_to_linear(source_preamp + analysis.effective_gain_db) as f32;
    }
    let latency_frames = if routes.is_empty() {
        channels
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
        // Report when the front speakers reach their own ears; side and rear
        // paths arrive later by design.
        routes
            .iter()
            .filter(|route| route.input == route.output)
            .map(|route| route.kernel.latency_frames)
            .max()
            .unwrap_or_default()
    };
    Ok(CompiledProfile {
        sample_rate: options.sample_rate,
        quantum: options.quantum,
        input_channels,
        output_channels: options.output_channels,
        downmix: None,
        routes,
        channels,
        analysis,
        latency_frames,
        output_limit: true,
    })
}

/// Gains folding 7.1 (FL FR FC LFE RL RR SL SR) into stereo, `[output][input]`:
/// center and surrounds at -3 dB, LFE dropped, as PipeWire's own downmix does.
fn surround_71_to_stereo() -> Vec<Vec<f32>> {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    vec![
        vec![1.0, 0.0, half, 0.0, half, 0.0, half, 0.0],
        vec![0.0, 1.0, half, 0.0, 0.0, half, 0.0, half],
    ]
}

/// Let a profile run on a sink with more input channels than it uses, by
/// downmixing the sink's channels first. Surround sinks fold into stereo.
pub fn widen_input(profile: &mut CompiledProfile, sink_channels: u32) -> Result<(), CompileError> {
    if sink_channels == profile.input_channels {
        return Ok(());
    }
    if profile.downmix.is_none() && profile.input_channels == 2 && sink_channels == 8 {
        profile.downmix = Some(surround_71_to_stereo());
        profile.input_channels = sink_channels;
        return Ok(());
    }
    Err(CompileError::UnsupportedInputWidth {
        profile: profile.input_channels,
        sink: sink_channels,
    })
}

fn kernel(impulse: Vec<f32>, options: &CompileOptions) -> ConvolutionKernel {
    let inherent_latency = impulse
        .iter()
        .enumerate()
        .max_by(|(_, left), (_, right)| left.abs().total_cmp(&right.abs()))
        .map(|(index, _)| index as u32)
        .unwrap_or_default();
    ConvolutionKernel {
        sample_rate: options.sample_rate,
        impulse,
        // Partitioned FFT convolution adds zero block latency; only the IR's
        // own peak delay shifts the signal.
        latency_frames: inherent_latency,
    }
}

fn resolve_asset(profile_root: &Path, requested: &Path) -> Result<PathBuf, CompileError> {
    let joined = if requested.is_absolute() {
        requested.to_owned()
    } else {
        profile_root.join(requested)
    };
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

fn db_to_linear(db: f64) -> f64 {
    10.0_f64.powf(db / 20.0)
}

#[cfg(test)]
mod comparison_tests {
    use super::*;
    use massiveeq_core::parse_text;

    #[test]
    fn comparison_attenuation_changes_gain_without_spending_headroom() {
        let profile = parse_text("boost", "Filter: ON PK Fc 1000 Hz Gain 6 dB Q 1");
        let mut compiled =
            compile_profile(&profile, &CompileOptions::stereo(48_000, 128, "/tmp")).unwrap();
        let final_peak = compiled.analysis.final_peak_db;
        let perceived = perceived_output_level_db(&compiled);
        attenuate_for_comparison(&mut compiled, -3.0).unwrap();
        assert!((compiled.analysis.final_peak_db - (final_peak - 3.0)).abs() < 1e-9);
        assert!((perceived_output_level_db(&compiled) - (perceived - 3.0)).abs() < 1e-9);
    }

    #[test]
    fn gained_bypass_uses_the_requested_runtime_level() {
        let compiled = compile_bypass_with_gain(48_000, 128, 2, -4.25);
        assert!((compiled.analysis.effective_gain_db + 4.25).abs() < 1e-9);
        assert!((compiled.channels[0].gain_linear - 10.0_f32.powf(-4.25 / 20.0)).abs() < 1e-6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use massiveeq_core::parse_text;
    use std::io::Write;

    fn write_float_wav(path: &Path, rate: u32, channels: u16, samples: &[f32]) {
        let data_size = (samples.len() * 4) as u32;
        let mut file = std::fs::File::create(path).unwrap();
        file.write_all(b"RIFF").unwrap();
        file.write_all(&(36 + data_size).to_le_bytes()).unwrap();
        file.write_all(b"WAVEfmt ").unwrap();
        file.write_all(&16_u32.to_le_bytes()).unwrap();
        file.write_all(&3_u16.to_le_bytes()).unwrap();
        file.write_all(&channels.to_le_bytes()).unwrap();
        file.write_all(&rate.to_le_bytes()).unwrap();
        file.write_all(&(rate * channels as u32 * 4).to_le_bytes())
            .unwrap();
        file.write_all(&(channels * 4).to_le_bytes()).unwrap();
        file.write_all(&32_u16.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&data_size.to_le_bytes()).unwrap();
        for sample in samples {
            file.write_all(&sample.to_le_bytes()).unwrap();
        }
    }

    #[test]
    fn limits_convolution_count_before_loading_assets() {
        let profile = massiveeq_core::parse_text("test", &"Convolution: assets/ir.wav\n".repeat(5));
        let options = CompileOptions::stereo(48_000, 128, "/tmp");
        assert!(matches!(
            compile_profile(&profile, &options),
            Err(CompileError::ConvolutionLimit)
        ));
    }

    #[test]
    fn limits_total_impulse_samples_before_compiling_kernels() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("large.wav");
        write_float_wav(&path, 384_000, 2, &[]);
        let data_bytes = 3_000_000_u32 * 2 * 4;
        let mut header = std::fs::read(&path).unwrap();
        header[4..8].copy_from_slice(&(36 + data_bytes).to_le_bytes());
        header[40..44].copy_from_slice(&data_bytes.to_le_bytes());
        std::fs::write(&path, header).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(u64::from(44 + data_bytes))
            .unwrap();
        let profile = parse_text("test", &"Convolution: large.wav\n".repeat(3));
        let options = CompileOptions::stereo(384_000, 128, temp.path());
        assert!(matches!(
            compile_profile(&profile, &options),
            Err(CompileError::Convolution(
                crate::convolution::IrError::TooLarge
            ))
        ));
    }

    #[test]
    fn eq_applies_on_top_of_convolution() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("assets")).unwrap();
        // A -6 dB flat IR, per ear and as an identity true-stereo matrix.
        write_float_wav(&temp.path().join("assets/mono.wav"), 48_000, 1, &[0.5]);
        write_float_wav(
            &temp.path().join("assets/matrix.wav"),
            48_000,
            4,
            &[0.5, 0.0, 0.0, 0.5],
        );
        for file in ["mono", "matrix"] {
            let profile = parse_text(
                "test",
                &format!("Filter: ON PK Fc 1000 Hz Gain 6 dB Q 1\nConvolution: assets/{file}.wav"),
            );
            let compiled =
                compile_profile(&profile, &CompileOptions::stereo(48_000, 64, temp.path()))
                    .unwrap();
            for channel in &compiled.analysis.channels {
                let at = |frequency: f64| {
                    channel
                        .response
                        .iter()
                        .min_by(|a, b| {
                            (a.frequency.ln() - frequency.ln())
                                .abs()
                                .total_cmp(&(b.frequency.ln() - frequency.ln()).abs())
                        })
                        .unwrap()
                        .gain_db
                };
                // IR -6 dB everywhere, plus the +6 dB peak at 1 kHz.
                assert!((at(1_000.0) - 0.0).abs() < 0.2, "{file}: {}", at(1_000.0));
                assert!((at(50.0) + 6.0).abs() < 0.2, "{file}: {}", at(50.0));
            }
            assert_eq!(compiled.channels[0].biquads.len(), 1);
        }
    }

    #[test]
    fn graph_smooths_an_impulse_response_comb() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("assets")).unwrap();
        // A direct sound and a half-level echo 5 ms later: a comb rippling
        // between +3.5 and -6 dB every 200 Hz, with mean power +0.97 dB.
        let mut impulse = vec![0.0_f32; 241];
        impulse[0] = 1.0;
        impulse[240] = 0.5;
        write_float_wav(&temp.path().join("assets/room.wav"), 48_000, 1, &impulse);
        let profile = parse_text("test", "Convolution: assets/room.wav");
        let compiled =
            compile_profile(&profile, &CompileOptions::stereo(48_000, 64, temp.path())).unwrap();
        for point in &compiled.analysis.channels[0].response {
            if (3_000.0..15_000.0).contains(&point.frequency) {
                assert!(
                    (point.gain_db - 0.97).abs() < 1.0,
                    "{} Hz: {} dB",
                    point.frequency,
                    point.gain_db
                );
            }
        }
    }

    #[test]
    fn narrow_high_gain_filter_still_receives_safety_attenuation() {
        let profile = parse_text("test", "Filter: ON PK Fc 1000 Hz Gain 60 dB Q 1000");
        let compiled =
            compile_profile(&profile, &CompileOptions::stereo(48_000, 256, "/tmp")).unwrap();
        assert!(compiled.analysis.final_peak_db <= -0.999);
        assert!(compiled.analysis.safety_attenuation_db < -50.0);
    }

    #[test]
    fn held_gain_ignores_matching_until_the_test_signal_would_clip() {
        let options = CompileOptions::stereo(48_000, 1024, ".");
        let flat = compile_profile(&parse_text("Flat", ""), &options).unwrap();
        let held = flat.analysis.effective_gain_db;
        let compile = |text: &str| compile_profile(&parse_text("Edit", text), &options).unwrap();
        // Normally a boost turns everything else down; held, it does not.
        let mut boosted = compile("Filter: ON PK Fc 3000 Hz Gain 6 dB Q 2");
        assert!(boosted.analysis.effective_gain_db < held - 1.0);
        hold_output_gain(&mut boosted, held, 11.0).unwrap();
        assert!((boosted.analysis.effective_gain_db - held).abs() < 1e-9);
        assert!(!boosted.analysis.headroom_limited);
        let gain = boosted.channels[0].gain_linear as f64;
        assert!((20.0 * gain.log10() - held).abs() < 1e-4);
        // A cut leaves the rest of the range where it was, too.
        let mut cut = compile("Filter: ON PK Fc 3000 Hz Gain -6 dB Q 2");
        hold_output_gain(&mut cut, held, 11.0).unwrap();
        assert!((cut.analysis.effective_gain_db - held).abs() < 1e-9);
        // Past the signal's own headroom, the gain gives way.
        let mut huge = compile("Filter: ON PK Fc 3000 Hz Gain 20 dB Q 2");
        hold_output_gain(&mut huge, held, 11.0).unwrap();
        assert!(huge.analysis.headroom_limited);
        assert!(huge.analysis.final_peak_db <= 10.0 + 1e-6);
        assert!(hold_output_gain(&mut cut, f64::NAN, 11.0).is_err());
    }

    #[test]
    fn k_weighted_match_is_exact_for_a_flat_gain_change() {
        let profile = parse_text("test", "Preamp: 6 dB");
        for rate in [44_100, 48_000, 96_000, 192_000] {
            let compiled =
                compile_profile(&profile, &CompileOptions::stereo(rate, 256, "/tmp")).unwrap();
            assert!((compiled.analysis.match_gain_db + 6.0).abs() < 0.01);
            assert!((compiled.analysis.final_peak_db + 1.0).abs() < 0.01);
            assert!(compiled.analysis.channels.iter().all(|channel| {
                channel
                    .response
                    .iter()
                    .all(|point| point.gain_db.abs() < 0.01)
            }));
        }
    }

    #[test]
    fn output_preamp_does_not_move_the_display_response() {
        let profile = parse_text("test", "Filter: ON PK Fc 1000 Hz Gain 8 dB Q 1");
        let normal =
            compile_profile(&profile, &CompileOptions::stereo(48_000, 256, "/tmp")).unwrap();
        let mut adjusted_options = CompileOptions::stereo(48_000, 256, "/tmp");
        adjusted_options.manual_trim_db = -20.0;
        let adjusted = compile_profile(&profile, &adjusted_options).unwrap();

        assert_ne!(
            normal.analysis.effective_gain_db,
            adjusted.analysis.effective_gain_db
        );
        for (normal, adjusted) in normal.analysis.channels[0]
            .response
            .iter()
            .zip(&adjusted.analysis.channels[0].response)
        {
            assert!((normal.gain_db - adjusted.gain_db).abs() < 1e-12);
        }
    }

    #[test]
    fn convolution_gain_is_included_in_match_and_headroom() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("assets")).unwrap();
        write_float_wav(&temp.path().join("assets/boost.wav"), 48_000, 1, &[4.0]);
        let profile = parse_text("test", "Convolution: assets/boost.wav");
        let compiled =
            compile_profile(&profile, &CompileOptions::stereo(48_000, 128, temp.path())).unwrap();
        assert!(compiled.analysis.final_peak_db <= -0.999);
        assert!(compiled.analysis.match_gain_db < -11.9);
    }

    /// A multichannel IR whose channel `c` is a single tap of `gain(c)` at
    /// sample `c`, so the output reveals which IR channel each path used.
    fn tagged_ir(channels: usize, gain: impl Fn(usize) -> f32) -> Vec<f32> {
        let frames = channels + 1;
        let mut samples = vec![0.0; frames * channels];
        for channel in 0..channels {
            samples[channel * channels + channel] = gain(channel);
        }
        samples
    }

    fn impulse_response(compiled: &CompiledProfile, input: usize) -> Vec<Vec<f32>> {
        let mut processor = crate::ProfileProcessor::new(compiled).unwrap();
        let frames = compiled.quantum as usize;
        let mut inputs = vec![vec![0.0_f32; frames]; compiled.input_channels as usize];
        inputs[input][0] = 1.0;
        let mut outputs = vec![vec![0.0_f32; frames]; compiled.output_channels as usize];
        // Run long enough for the two-stage convolver's tail to come out.
        let mut collected = vec![Vec::new(); outputs.len()];
        for block in 0..8 {
            if block == 1 {
                inputs[input][0] = 0.0;
            }
            processor.process(&inputs, &mut outputs, frames).unwrap();
            for (all, output) in collected.iter_mut().zip(&outputs) {
                all.extend_from_slice(output);
            }
        }
        collected
    }

    /// The single tap in a response, as (sample, value).
    fn tap(response: &[f32]) -> Option<(usize, f32)> {
        let taps = response
            .iter()
            .enumerate()
            .filter(|(_, value)| value.abs() > 1e-4)
            .collect::<Vec<_>>();
        assert!(taps.len() <= 1, "expected one tap, got {taps:?}");
        taps.first().map(|(index, value)| (*index, **value))
    }

    #[test]
    fn true_stereo_ir_crossfeeds_each_input_to_both_ears() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("assets")).unwrap();
        let gain = |channel: usize| 0.1 * (channel + 1) as f32;
        write_float_wav(
            &temp.path().join("assets/room.wav"),
            48_000,
            4,
            &tagged_ir(4, gain),
        );
        let profile = parse_text("test", "Convolution: assets/room.wav");
        let compiled =
            compile_profile(&profile, &CompileOptions::stereo(48_000, 64, temp.path())).unwrap();
        assert_eq!(compiled.input_channels, 2);
        assert_eq!(compiled.routes.len(), 4);
        let scale = compiled.channels[0].gain_linear;
        // L→L, L→R, R→L, R→R are IR channels 0, 1, 2, 3.
        for (input, output, ir_channel) in [(0, 0, 0), (0, 1, 1), (1, 0, 2), (1, 1, 3)] {
            let (at, value) = tap(&impulse_response(&compiled, input)[output]).unwrap();
            assert_eq!(at, ir_channel, "input {input} output {output}");
            assert!((value - gain(ir_channel) * scale).abs() < 1e-4);
        }
    }

    #[test]
    fn true_stereo_transients_stay_below_the_output_ceiling() {
        let temp = tempfile::tempdir().unwrap();
        let ceiling = 10.0_f32.powf(-1.0 / 20.0);
        for sample_rate in [44_100, 48_000, 96_000] {
            // Each left-ear path is [1, 1, -1], each right-ear path half
            // that. The frequency peak is 2*sqrt(5) at the left ear, but
            // bounded stereo input [-1, 1, 1] produces a sample of 6.
            // Frequency-response headroom alone therefore misses this peak.
            write_float_wav(
                &temp.path().join("room.wav"),
                sample_rate,
                4,
                &[
                    1.0, 0.5, 1.0, 0.5, 1.0, 0.5, 1.0, 0.5, -1.0, -0.5, -1.0, -0.5,
                ],
            );
            let profile = parse_text("test", "Convolution: room.wav");
            let compiled = compile_profile(
                &profile,
                &CompileOptions::stereo(sample_rate, 64, temp.path()),
            )
            .unwrap();
            assert!(compiled.analysis.final_peak_db <= -0.999);
            let run = |compiled: &CompiledProfile, amplitude: f32| {
                let mut processor = crate::ProfileProcessor::new(compiled).unwrap();
                let mut collected = [Vec::new(), Vec::new()];
                for block in 0..8 {
                    let mut input = vec![0.0; 64];
                    // The transient crosses a processing-block boundary.
                    for (frame, sample) in input.iter_mut().enumerate() {
                        *sample = match block * 64 + frame {
                            62 => -amplitude,
                            63 | 64 => amplitude,
                            _ => 0.0,
                        };
                    }
                    let mut output = vec![vec![0.0; 64]; 2];
                    processor
                        .process(&[&input, &input], &mut output, 64)
                        .unwrap();
                    for (collected, output) in collected.iter_mut().zip(output) {
                        collected.extend(output);
                    }
                }
                collected
            };
            let mut unlimited = compiled.clone();
            unlimited.output_limit = false;
            let unprotected = run(&unlimited, 1.0);
            assert!(unprotected[0].iter().any(|sample| sample.abs() > 1.19));
            let protected = run(&compiled, 1.0);
            let peak = protected[0]
                .iter()
                .map(|sample| sample.abs())
                .fold(0.0_f32, f32::max);
            assert!(
                peak <= ceiling + 1e-6,
                "{sample_rate} Hz: transient reached {peak}, ceiling {ceiling}"
            );
            assert!((peak - ceiling).abs() < 1e-5);
            for (left, right) in protected[0].iter().zip(&protected[1]) {
                assert!((right - left * 0.5).abs() < 1e-5, "stereo balance changed");
            }
            // Ordinary levels retain the original convolution exactly.
            assert_eq!(run(&compiled, 0.1), run(&unlimited, 0.1));
        }
    }

    #[test]
    fn hesuvi_ir_folds_71_into_two_ears_in_hesuvi_order() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("assets")).unwrap();
        write_float_wav(
            &temp.path().join("assets/hesuvi.wav"),
            48_000,
            14,
            &tagged_ir(14, |_| 0.5),
        );
        let profile = parse_text("test", "Convolution: assets/hesuvi.wav");
        let compiled =
            compile_profile(&profile, &CompileOptions::stereo(48_000, 64, temp.path())).unwrap();
        assert_eq!(compiled.input_channels, 8);
        // Inputs FL FR FC LFE RL RR SL SR -> (left ear, right ear) HeSuVi channels.
        let expected = [
            (0, 1),
            (8, 7),
            (6, 13),
            (6, 13),
            (4, 5),
            (12, 11),
            (2, 3),
            (10, 9),
        ];
        for (input, (left, right)) in expected.into_iter().enumerate() {
            let response = impulse_response(&compiled, input);
            assert_eq!(tap(&response[0]).unwrap().0, left, "input {input} left ear");
            assert_eq!(
                tap(&response[1]).unwrap().0,
                right,
                "input {input} right ear"
            );
        }
    }

    #[test]
    fn matrix_ir_needs_stereo_output_and_matches_stereo_loudness() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("assets")).unwrap();
        // Identity true-stereo IR: each input straight to its own ear.
        write_float_wav(
            &temp.path().join("assets/identity.wav"),
            48_000,
            4,
            &[1.0, 0.0, 0.0, 1.0],
        );
        let profile = parse_text("test", "Convolution: assets/identity.wav");
        let compiled =
            compile_profile(&profile, &CompileOptions::stereo(48_000, 64, temp.path())).unwrap();
        assert!(compiled.analysis.match_gain_db.abs() < 0.01);
        assert!((compiled.analysis.final_peak_db + 1.0).abs() < 0.01);
        assert!(compiled.analysis.channels.iter().all(|channel| {
            channel
                .response
                .iter()
                .all(|point| point.gain_db.abs() < 0.01)
        }));

        let mut mono = CompileOptions::stereo(48_000, 64, temp.path());
        mono.output_channels = 1;
        assert!(matches!(
            compile_profile(&profile, &mono),
            Err(CompileError::MatrixNeedsStereoOutput)
        ));
    }

    #[test]
    fn stereo_profile_on_a_surround_sink_hears_a_downmix() {
        let mut compiled = compile_bypass(48_000, 64, 2);
        widen_input(&mut compiled, 8).unwrap();
        assert_eq!(compiled.input_channels, 8);
        // Side left reaches only the left ear, at -3 dB.
        let response = impulse_response(&compiled, 6);
        let (_, left) = tap(&response[0]).unwrap();
        assert!((left - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5);
        assert!(tap(&response[1]).is_none());
        // LFE is dropped, as in PipeWire's downmix.
        assert!(
            impulse_response(&compiled, 3)
                .iter()
                .all(|ear| tap(ear).is_none())
        );
        assert!(widen_input(&mut compile_bypass(48_000, 64, 1), 8).is_err());
    }

    #[test]
    fn stereo_ir_uses_round_robin_channels_and_resamples() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("assets")).unwrap();
        write_float_wav(
            &temp.path().join("assets/stereo.wav"),
            44_100,
            2,
            &[1.0, 0.5, 0.0, 0.0],
        );
        let profile = parse_text("test", "Convolution: assets/stereo.wav");
        let compiled =
            compile_profile(&profile, &CompileOptions::stereo(48_000, 128, temp.path())).unwrap();
        assert_eq!(compiled.channels.len(), 2);
        assert!(compiled.channels[0].convolutions[0].impulse[0] > 0.8);
        assert!(compiled.channels[1].convolutions[0].impulse[0] > 0.4);
        assert_eq!(compiled.channels[0].convolutions[0].sample_rate, 48_000);
    }

    #[test]
    fn convolution_latency_matches_measured_impulse_peak() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir(temp.path().join("assets")).unwrap();
        // Minimum-phase GraphicEQ uses zero-latency partitioned convolution.
        let graphic = parse_text("graphic", "GraphicEQ: 20 0; 1000 3; 20000 0");
        let compiled_graphic =
            compile_profile(&graphic, &CompileOptions::stereo(48_000, 128, temp.path())).unwrap();
        assert_eq!(compiled_graphic.latency_frames, 0);

        // An IR whose peak is delayed by 37 samples shifts the impulse by 37 samples,
        // without adding an extra quantum of latency.
        let mut ir = vec![0.0_f32; 64];
        ir[37] = 1.0;
        write_float_wav(&temp.path().join("assets/delayed.wav"), 48_000, 1, &ir);
        let delayed = parse_text("delayed", "Convolution: assets/delayed.wav");
        let compiled_delayed =
            compile_profile(&delayed, &CompileOptions::stereo(48_000, 128, temp.path())).unwrap();
        assert_eq!(compiled_delayed.latency_frames, 37);
        let (measured_peak, _) = tap(&impulse_response(&compiled_delayed, 0)[0]).unwrap();
        assert_eq!(measured_peak, 37);
    }

    #[test]
    fn manual_preamp_keeps_its_level_and_the_limiter() {
        let profile = massiveeq_core::parse_text(
            "Manual",
            "# MassiveEQ preamp: manual\nPreamp: 0 dB\nFilter: ON PK Fc 1000 Hz Gain 12 dB Q 1\n",
        );
        let mut options = CompileOptions::stereo(48_000, 256, ".");
        options.manual_trim_db = 6.0;
        let compiled = compile_profile(&profile, &options).unwrap();
        assert!((compiled.analysis.effective_gain_db - 6.0).abs() < 1e-9);
        assert!(compiled.analysis.final_peak_db > 17.0);
        assert!(
            (perceived_output_level_db(&compiled) - (6.0 - compiled.analysis.match_gain_db)).abs()
                < 1e-9
        );
        let mut processor = crate::ProfileProcessor::new(&compiled).unwrap();
        let ceiling = db_to_linear(-1.0) as f32;
        let mut peak = 0.0_f32;
        for block in 0..40 {
            let input: Vec<f32> = (0..256)
                .map(|frame| ((block * 256 + frame) as f32 * std::f32::consts::TAU / 48.0).sin())
                .collect();
            let mut output = vec![vec![0.0; 256]; 2];
            processor
                .process(&[&input, &input], &mut output, 256)
                .unwrap();
            for sample in output.iter().flatten() {
                peak = peak.max(sample.abs());
            }
        }
        assert!(peak <= ceiling + 1e-6, "peak {peak} passed {ceiling}");
        assert!(peak > 0.5);
    }
}
