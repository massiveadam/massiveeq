use crate::{
    CompileError,
    compiler::{CompiledChannel, MatrixRoute},
};
use rustfft::{FftPlanner, num_complex::Complex64};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResponsePoint {
    pub frequency: f64,
    pub gain_db: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelResponse {
    pub source_preamp_db: f64,
    pub uncorrected_peak_db: f64,
    pub response: Vec<ResponsePoint>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompiledAnalysis {
    pub channels: Vec<ChannelResponse>,
    pub match_gain_db: f64,
    pub manual_trim_db: f64,
    pub safety_attenuation_db: f64,
    pub effective_gain_db: f64,
    pub final_peak_db: f64,
    pub headroom_limited: bool,
}

struct FirTransfer {
    values: Vec<Complex64>,
    fft_len: usize,
    sample_rate: f64,
}

impl FirTransfer {
    fn new(impulse: &[f32], sample_rate: u32) -> Self {
        let fft_len = (impulse.len().saturating_mul(2))
            .max(sample_rate as usize * 2)
            .next_power_of_two();
        let mut values = vec![Complex64::new(0.0, 0.0); fft_len];
        for (value, sample) in values.iter_mut().zip(impulse) {
            value.re = *sample as f64;
        }
        FftPlanner::<f64>::new()
            .plan_fft_forward(fft_len)
            .process(&mut values);
        Self {
            values,
            fft_len,
            sample_rate: sample_rate as f64,
        }
    }

    fn at(&self, frequency: f64) -> Complex64 {
        let position = frequency * self.fft_len as f64 / self.sample_rate;
        let lower = position.floor() as usize;
        let upper = (lower + 1).min(self.fft_len / 2);
        let amount = position - lower as f64;
        self.values[lower] * (1.0 - amount) + self.values[upper] * amount
    }
}

/// Matrix paths into one output, for analysing a multichannel impulse response.
struct OutputPaths {
    /// The output's own front speaker (front left for the left ear).
    direct: Option<usize>,
    /// Every path a stereo source takes into this output.
    stereo: Vec<FirTransfer>,
}

pub fn analyze_compiled(
    channels: &[CompiledChannel],
    routes: &[MatrixRoute],
    source_preamps: &[f64],
    sample_rate: u32,
    manual_trim_db: f64,
    manual_preamp: bool,
) -> Result<CompiledAnalysis, CompileError> {
    let firs = channels
        .iter()
        .map(|channel| {
            channel
                .convolutions
                .iter()
                .map(|kernel| FirTransfer::new(&kernel.impulse, sample_rate))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    // Stereo programme feeds inputs 0 and 1. Rear and center speakers are left
    // out of loudness and headroom: they carry nothing for stereo music, and
    // counting all 7.1 channels at full scale at once would bury normal use.
    let paths = (!routes.is_empty()).then(|| {
        (0..channels.len())
            .map(|output| OutputPaths {
                direct: routes
                    .iter()
                    .filter(|route| route.output == output && route.input < 2)
                    .position(|route| route.input == output),
                stereo: routes
                    .iter()
                    .filter(|route| route.output == output && route.input < 2)
                    .map(|route| FirTransfer::new(&route.kernel.impulse, sample_rate))
                    .collect(),
            })
            .collect::<Vec<_>>()
    });
    let max_frequency = 20_000.0_f64.min(sample_rate as f64 * 0.499);
    let mut energy_frequencies = log_grid(20.0, max_frequency, 16_384);
    for channel in channels {
        energy_frequencies.extend(channel.peak_candidates.iter().copied());
    }
    energy_frequencies.sort_by(f64::total_cmp);
    energy_frequencies.dedup_by(|left, right| (*left - *right).abs() < 1e-9);

    let same = channels.len() == 2
        && routes.is_empty()
        && source_preamps[0] == source_preamps[1]
        && channels[0].biquads == channels[1].biquads
        && channels.iter().all(|c| c.convolutions.is_empty());
    let count = if same { 1 } else { channels.len() };
    let preamps: Vec<_> = source_preamps
        .iter()
        .map(|db| 10.0_f64.powf(db / 20.))
        .collect();
    let equalizer = |channel_index: usize, frequency: f64| {
        let channel = &channels[channel_index];
        let mut response = Complex64::new(preamps[channel_index], 0.);
        let z = Complex64::from_polar(1., -2. * PI * frequency / sample_rate as f64);
        for coefficients in &channel.biquads {
            response *= coefficients.at(z);
        }
        response
    };
    let transfer = |channel_index: usize, frequency: f64| {
        let mut response = equalizer(channel_index, frequency);
        for fir in &firs[channel_index] {
            response *= fir.at(frequency);
        }
        response
    };
    // The impulse responses on the graph's path: the channel's own, then the
    // output's own speaker for a matrix IR.
    let direct = |channel_index: usize| {
        paths.as_ref().and_then(|paths| {
            paths[channel_index]
                .direct
                .map(|i| &paths[channel_index].stereo[i])
        })
    };
    let bin_width = |channel_index: usize| {
        firs[channel_index]
            .iter()
            .chain(direct(channel_index))
            .map(|fir| fir.sample_rate / fir.fft_len as f64)
            .fold(f64::INFINITY, f64::min)
    };
    let has_impulse =
        |channel_index: usize| !firs[channel_index].is_empty() || direct(channel_index).is_some();
    let impulse = |channel_index: usize, frequency: f64| {
        let mut response =
            direct(channel_index).map_or(Complex64::new(1.0, 0.0), |fir| fir.at(frequency));
        for fir in &firs[channel_index] {
            response *= fir.at(frequency);
        }
        response
    };
    // What the graph shows: the EQ exactly, times the impulse response's
    // magnitude power-averaged over a sixth of an octave. Room and binaural
    // IRs are dense combs; unsmoothed they bury the EQ curve.
    let display = |channel_index: usize, frequency: f64| {
        let equalizer = equalizer(channel_index, frequency).norm();
        if !has_impulse(channel_index) {
            return equalizer;
        }
        // Average every FFT bin in the window, so dense detail cannot alias.
        let low = frequency * 2.0_f64.powf(-1.0 / 12.0);
        let high = (frequency * 2.0_f64.powf(1.0 / 12.0)).min(sample_rate as f64 * 0.499);
        let points = ((high - low) / bin_width(channel_index))
            .ceil()
            .clamp(8.0, 4096.0) as usize;
        let power = (0..points)
            .map(|step| {
                let at = low + (high - low) * step as f64 / (points - 1) as f64;
                impulse(channel_index, at).norm_sqr()
            })
            .sum::<f64>()
            / points as f64;
        equalizer * power.sqrt()
    };
    // Output power for uncorrelated unit-power stereo input.
    let power = |channel_index: usize, frequency: f64, response: Complex64| {
        let paths = paths.as_ref().map_or(1.0, |paths| {
            paths[channel_index]
                .stereo
                .iter()
                .map(|fir| fir.at(frequency).norm_sqr())
                .sum()
        });
        response.norm_sqr() * paths
    };
    // Worst-case magnitude, with every stereo path adding in phase.
    let magnitude_at = |channel_index: usize, frequency: f64, response: Complex64| {
        let paths = paths.as_ref().map_or(1.0, |paths| {
            paths[channel_index]
                .stereo
                .iter()
                .map(|fir| fir.at(frequency).norm())
                .sum()
        });
        response.norm() * paths
    };

    let magnitude = |i, f| magnitude_at(i, f, transfer(i, f));
    let mut peak = f64::NEG_INFINITY;
    let weights = bs1770_k_weighting_coefficients(sample_rate as f64);
    let mut bypass_energy = 0.0;
    let mut profile_energy = 0.0;
    let mut previous_log = None;
    for frequency in &energy_frequencies {
        let log_frequency = frequency.ln();
        let width = previous_log
            .map(|value| log_frequency - value)
            .unwrap_or(0.0);
        previous_log = Some(log_frequency);
        let weight = k_weight_power(*frequency, sample_rate as f64, weights) * width;
        bypass_energy += weight * channels.len() as f64;
        let energy = (0..count)
            .map(|channel| {
                let response = transfer(channel, *frequency);
                peak = peak.max(linear_to_db(magnitude_at(channel, *frequency, response)));
                power(channel, *frequency, response) * weight
            })
            .sum::<f64>();
        profile_energy += if same { energy * 2. } else { energy };
    }
    if !bypass_energy.is_finite() || !profile_energy.is_finite() || profile_energy <= 0.0 {
        return Err(CompileError::NonFiniteResponse);
    }
    let match_gain_db = -10.0 * (profile_energy / bypass_energy).log10();

    let coarse = log_grid(20., max_frequency, 8192);
    for channel_index in 0..count {
        let values: Vec<_> = coarse
            .iter()
            .map(|f| linear_to_db(magnitude(channel_index, *f)))
            .collect();
        for (window, y) in coarse.windows(3).zip(values.windows(3)) {
            // Refine plateau edges but not constant interiors.
            if y[1] >= y[0] && y[1] >= y[2] && (y[1] > y[0] || y[1] > y[2]) {
                peak = peak.max(refine_peak(window[0], window[2], |frequency| {
                    linear_to_db(magnitude(channel_index, frequency))
                }));
            }
        }
    }
    // Loudness comparisons read `match_gain_db`, so a manual preamp cancels it
    // through the correction term instead of zeroing it.
    let safety_attenuation_db = if manual_preamp {
        -match_gain_db
    } else {
        (-1.0 - peak - match_gain_db - manual_trim_db).min(0.0)
    };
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

    let graph_frequencies = log_grid(20.0, max_frequency, 512);
    let responses = channels
        .iter()
        .enumerate()
        .map(|(channel_index, _)| ChannelResponse {
            source_preamp_db: source_preamps[channel_index],
            uncorrected_peak_db: graph_frequencies
                .iter()
                .map(|frequency| linear_to_db(magnitude(channel_index, *frequency)))
                .fold(f64::NEG_INFINITY, f64::max),
            response: graph_frequencies
                .iter()
                .map(|frequency| ResponsePoint {
                    frequency: *frequency,
                    // Match Squiglink's editing model: graph only the EQ/IR
                    // transfer. Source preamp, perceptual match, correction,
                    // and safety attenuation belong to the separate preamp
                    // readout and must not vertically translate the curve.
                    gain_db: linear_to_db(display(channel_index, *frequency))
                        - source_preamps[channel_index],
                })
                .collect(),
        })
        .collect();
    Ok(CompiledAnalysis {
        channels: responses,
        match_gain_db,
        manual_trim_db,
        safety_attenuation_db,
        effective_gain_db,
        final_peak_db,
        headroom_limited: !manual_preamp && safety_attenuation_db < -0.005,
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

fn k_weight_power(
    frequency: f64,
    sample_rate: f64,
    (shelf_b, shelf_a, rlb_b, rlb_a): ([f64; 3], [f64; 3], [f64; 3], [f64; 3]),
) -> f64 {
    (normalized_transfer(frequency, sample_rate, shelf_b, shelf_a)
        * normalized_transfer(frequency, sample_rate, rlb_b, rlb_a))
    .norm_sqr()
}

fn bs1770_k_weighting_coefficients(sample_rate: f64) -> ([f64; 3], [f64; 3], [f64; 3], [f64; 3]) {
    // ITU-R BS.1770-5 Annex 1 filter parameters. The bilinear-transform
    // equations reproduce the normative 48 kHz coefficients and retain the
    // same analogue corner frequencies at every supported PipeWire rate.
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

fn normalized_transfer(f: f64, rate: f64, b: [f64; 3], a: [f64; 3]) -> Complex64 {
    let z1 = Complex64::from_polar(1.0, -2.0 * PI * f / rate);
    let z2 = z1 * z1;
    (b[0] + b[1] * z1 + b[2] * z2) / (a[0] + a[1] * z1 + a[2] * z2)
}

fn linear_to_db(value: f64) -> f64 {
    20.0 * value.max(1e-30).log10()
}

pub fn listening_analysis(summary: CompiledAnalysis) -> massiveeq_core::ProfileAnalysis {
    let channel = |channel: &ChannelResponse| massiveeq_core::ChannelAnalysis {
        preamp_db: channel.source_preamp_db,
        peak_db: channel.uncorrected_peak_db,
        response: channel
            .response
            .iter()
            .map(|point| massiveeq_core::analysis::ResponsePoint {
                frequency: point.frequency,
                gain_db: point.gain_db,
            })
            .collect(),
    };
    massiveeq_core::ProfileAnalysis {
        left: channel(&summary.channels[0]),
        right: channel(&summary.channels[1]),
        match_gain_db: summary.match_gain_db,
        manual_trim_db: summary.manual_trim_db,
        safety_attenuation_db: summary.safety_attenuation_db,
        effective_gain_db: summary.effective_gain_db,
        headroom_limited: summary.headroom_limited,
    }
}

#[cfg(test)]
mod tests {
    use super::bs1770_k_weighting_coefficients;

    #[test]
    fn matches_original_analysis_to_a_nanodecibel() {
        let text = (1..=10)
            .map(|i| format!("Filter {i}: ON PK Fc {} Hz Gain 3 dB Q 1\n", i * 250))
            .collect::<String>();
        let p = massiveeq_core::parse_text("x", &text);
        let a = crate::compile_profile(&p, &crate::CompileOptions::stereo(48000, 256, "."))
            .unwrap()
            .analysis;
        // Captured from the original independent per-channel multi-pass analysis.
        assert!((a.match_gain_db + 9.96385565285053).abs() < 1e-9);
        assert!((a.effective_gain_db + 18.106597956830754).abs() < 1e-9);
        for point in &a.channels[0].response {
            let old: f64 = p
                .filters
                .iter()
                .map(|filter| {
                    massiveeq_core::analysis::filter_gain_db(filter, point.frequency, 48000.)
                })
                .sum();
            assert!((point.gain_db - old).abs() < 1e-9);
        }
    }
    #[test]
    fn k_weighting_reproduces_normative_48khz_coefficients() {
        let (shelf_b, shelf_a, rlb_b, rlb_a) = bs1770_k_weighting_coefficients(48_000.0);
        let expected_shelf_b = [
            1.535_124_859_586_97,
            -2.691_696_189_406_38,
            1.198_392_810_852_85,
        ];
        let expected_shelf_a = [1.0, -1.690_659_293_182_41, 0.732_480_774_215_85];
        let expected_rlb_a = [1.0, -1.990_047_454_833_98, 0.990_072_250_366_21];
        for (actual, expected) in shelf_b.into_iter().zip(expected_shelf_b) {
            assert!((actual - expected).abs() < 1e-12);
        }
        for (actual, expected) in shelf_a.into_iter().zip(expected_shelf_a) {
            assert!((actual - expected).abs() < 1e-12);
        }
        assert_eq!(rlb_b, [1.0, -2.0, 1.0]);
        for (actual, expected) in rlb_a.into_iter().zip(expected_rlb_a) {
            assert!((actual - expected).abs() < 1e-12);
        }
    }
}
