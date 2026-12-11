use rustfft::{FftPlanner, num_complex::Complex64};
use std::{
    ffi::{CStr, c_char, c_int, c_long, c_void},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};
use thiserror::Error;

pub const MAX_IR_SAMPLES: usize = 16 * 1024 * 1024;

const SFM_READ: c_int = 0x10;
const SRC_SINC_BEST_QUALITY: c_int = 0;

#[repr(C)]
struct SfInfo {
    frames: i64,
    samplerate: c_int,
    channels: c_int,
    format: c_int,
    sections: c_int,
    seekable: c_int,
}

#[repr(C)]
struct SrcData {
    data_in: *const f32,
    data_out: *mut f32,
    input_frames: c_long,
    output_frames: c_long,
    input_frames_used: c_long,
    output_frames_gen: c_long,
    end_of_input: c_int,
    src_ratio: f64,
}

#[link(name = "sndfile")]
unsafe extern "C" {
    fn sf_open_fd(fd: c_int, mode: c_int, info: *mut SfInfo, close_desc: c_int) -> *mut c_void;
    fn sf_readf_float(handle: *mut c_void, samples: *mut f32, frames: i64) -> i64;
    fn sf_close(handle: *mut c_void) -> c_int;
    fn sf_strerror(handle: *mut c_void) -> *const c_char;
}

#[link(name = "samplerate")]
unsafe extern "C" {
    fn src_simple(data: *mut SrcData, converter_type: c_int, channels: c_int) -> c_int;
    fn src_strerror(error: c_int) -> *const c_char;
}

#[derive(Debug, Error)]
pub enum IrError {
    #[error("could not open impulse response {path}: {message}")]
    Open { path: PathBuf, message: String },
    #[error("could not decode impulse response {path}: {message}")]
    Decode { path: PathBuf, message: String },
    #[error("impulse response is empty")]
    Empty,
    #[error("impulse response is longer than 10 seconds")]
    TooLong,
    #[error("unsupported impulse response header")]
    InvalidHeader,
    #[error("impulse response exceeds the sample limit")]
    TooLarge,
    #[error("impulse response contains a non-finite sample")]
    NonFinite,
    #[error("invalid target sample rate {0}")]
    InvalidRate(u32),
    #[error("impulse response resampling failed: {0}")]
    Resample(String),
}

#[derive(Debug, Clone)]
pub struct IrData {
    pub source_rate: u32,
    pub sample_rate: u32,
    pub channels: Vec<Vec<f32>>,
}

impl IrData {
    pub fn frames(&self) -> usize {
        self.channels.first().map(Vec::len).unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub struct ConvolutionKernel {
    pub sample_rate: u32,
    pub impulse: Vec<f32>,
    pub latency_frames: u32,
}

impl ConvolutionKernel {
    pub fn transfer_grid(&self, fft_len: usize) -> Vec<Complex64> {
        let length = fft_len.max(self.impulse.len()).next_power_of_two();
        let mut values = vec![Complex64::new(0.0, 0.0); length];
        for (value, sample) in values.iter_mut().zip(&self.impulse) {
            value.re = *sample as f64;
        }
        FftPlanner::<f64>::new()
            .plan_fft_forward(length)
            .process(&mut values);
        values
    }
}

pub fn load_ir(path: &Path, target_rate: u32) -> Result<IrData, IrError> {
    load_ir_with_limit(path, target_rate, MAX_IR_SAMPLES)
}

pub(crate) fn load_ir_with_limit(
    path: &Path,
    target_rate: u32,
    sample_limit: usize,
) -> Result<IrData, IrError> {
    if !(8_000..=384_000).contains(&target_rate) {
        return Err(IrError::InvalidRate(target_rate));
    }
    let file =
        massiveeq_core::file_io::open_regular(path, massiveeq_core::file_io::MAX_IMPORT_BYTES)
            .map_err(|error| IrError::Open {
                path: path.to_owned(),
                message: error.to_string(),
            })?;
    let mut info = SfInfo {
        frames: 0,
        samplerate: 0,
        channels: 0,
        format: 0,
        sections: 0,
        seekable: 0,
    };
    // SAFETY: file and info remain live; libsndfile does not own the descriptor.
    let handle = unsafe { sf_open_fd(file.as_raw_fd(), SFM_READ, &mut info, 0) };
    if handle.is_null() {
        return Err(IrError::Open {
            path: path.to_owned(),
            message: sndfile_error(handle),
        });
    }
    let result = (|| {
        let (samples, _) = validate_header(&info, target_rate, sample_limit)?;
        let channels = info.channels as usize;
        let mut interleaved = vec![0.0_f32; samples];
        // SAFETY: the buffer is sized for the requested number of interleaved frames.
        let read = unsafe { sf_readf_float(handle, interleaved.as_mut_ptr(), info.frames) };
        if read != info.frames {
            return Err(IrError::Decode {
                path: path.to_owned(),
                message: sndfile_error(handle),
            });
        }
        if !interleaved.iter().all(|value| value.is_finite()) {
            return Err(IrError::NonFinite);
        }
        let resampled = if info.samplerate as u32 == target_rate {
            interleaved
        } else {
            resample_interleaved(
                &interleaved,
                channels,
                info.samplerate as u32,
                target_rate,
                sample_limit,
            )?
        };
        let mut planar = vec![Vec::with_capacity(resampled.len() / channels); channels];
        for frame in resampled.chunks_exact(channels) {
            for (channel, sample) in planar.iter_mut().zip(frame) {
                channel.push(*sample);
            }
        }
        Ok(IrData {
            source_rate: info.samplerate as u32,
            sample_rate: target_rate,
            channels: planar,
        })
    })();
    // SAFETY: handle came from sf_open and has not been closed.
    let _ = unsafe { sf_close(handle) };
    result
}

fn resample_interleaved(
    input: &[f32],
    channels: usize,
    source_rate: u32,
    target_rate: u32,
    sample_limit: usize,
) -> Result<Vec<f32>, IrError> {
    let input_frames = input.len() / channels;
    let ratio = target_rate as f64 / source_rate as f64;
    let output_frames = ((input_frames as f64 * ratio).ceil() as usize + 256).max(1);
    let samples = output_frames
        .checked_mul(channels)
        .filter(|count| *count <= sample_limit)
        .ok_or(IrError::TooLarge)?;
    let mut output = vec![0.0_f32; samples];
    let mut data = SrcData {
        data_in: input.as_ptr(),
        data_out: output.as_mut_ptr(),
        input_frames: input_frames as c_long,
        output_frames: output_frames as c_long,
        input_frames_used: 0,
        output_frames_gen: 0,
        end_of_input: 1,
        src_ratio: ratio,
    };
    // SAFETY: input/output buffers and frame counts agree and remain live for the call.
    let error = unsafe { src_simple(&mut data, SRC_SINC_BEST_QUALITY, channels as c_int) };
    if error != 0 {
        // SAFETY: libsamplerate returns a static NUL-terminated error string.
        let message = unsafe { CStr::from_ptr(src_strerror(error)) }
            .to_string_lossy()
            .into_owned();
        return Err(IrError::Resample(message));
    }
    let generated = usize::try_from(data.output_frames_gen)
        .ok()
        .filter(|frames| (1..=output_frames).contains(frames))
        .ok_or_else(|| IrError::Resample("resampling produced no audio".into()))?;
    output.truncate(generated * channels);
    // Resampling keeps sample values, so an impulse response resampled to R
    // times the rate sums to R times as much: R times the gain. Scale it back
    // so it plays at the same level at every rate.
    let scale = (source_rate as f64 / target_rate as f64) as f32;
    for sample in &mut output {
        *sample *= scale;
    }
    if !output.iter().all(|sample| sample.is_finite()) {
        return Err(IrError::NonFinite);
    }
    Ok(output)
}

fn sndfile_error(handle: *mut c_void) -> String {
    // SAFETY: libsndfile permits a null handle here and returns a static string.
    let pointer = unsafe { sf_strerror(handle) };
    if pointer.is_null() {
        "unknown libsndfile error".into()
    } else {
        // SAFETY: pointer is a NUL-terminated static error string.
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    }
}

fn validate_header(
    info: &SfInfo,
    target_rate: u32,
    sample_limit: usize,
) -> Result<(usize, usize), IrError> {
    if !(8_000..=384_000).contains(&info.samplerate)
        || usize::try_from(info.channels)
            .ok()
            .and_then(massiveeq_core::ImpulseLayout::from_channels)
            .is_none()
    {
        return Err(IrError::InvalidHeader);
    }
    if info.frames <= 0 {
        return Err(IrError::Empty);
    }
    if info.frames > i64::from(info.samplerate) * 10 {
        return Err(IrError::TooLong);
    }
    let frames = usize::try_from(info.frames).map_err(|_| IrError::TooLarge)?;
    let channels = info.channels as usize;
    let samples = frames
        .checked_mul(channels)
        .filter(|count| *count <= sample_limit)
        .ok_or(IrError::TooLarge)?;
    let output_frames = if target_rate == info.samplerate as u32 {
        frames
    } else {
        (frames as u64 * u64::from(target_rate)).div_ceil(info.samplerate as u64) as usize + 256
    };
    let output_samples = output_frames
        .checked_mul(channels)
        .filter(|count| *count <= sample_limit)
        .ok_or(IrError::TooLarge)?;
    Ok((samples, output_samples))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_an_impulse_responses_gain() {
        // A smooth low-pass IR summing to 1: 0 dB at DC at any rate.
        let taps = 64;
        let window = (0..taps)
            .map(|n| {
                (std::f32::consts::PI * n as f32 / (taps - 1) as f32)
                    .sin()
                    .powi(2)
            })
            .collect::<Vec<_>>();
        let total = window.iter().sum::<f32>();
        let stereo = window
            .iter()
            .flat_map(|sample| [sample / total, 0.5 * sample / total])
            .collect::<Vec<_>>();
        for (from, to) in [(48_000, 96_000), (96_000, 48_000), (44_100, 192_000)] {
            let output = resample_interleaved(&stereo, 2, from, to, usize::MAX).unwrap();
            for (channel, expected) in [(0, 1.0), (1, 0.5)] {
                let gain = output.iter().skip(channel).step_by(2).sum::<f32>();
                assert!(
                    (gain - expected).abs() < 0.01 * expected,
                    "{from} -> {to} Hz: DC gain {gain}, expected {expected}"
                );
            }
        }
    }

    fn wav(channels: u16, rate: u32) -> Vec<u8> {
        let data_len = u32::from(channels) * 4 * 2;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&channels.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        bytes.extend_from_slice(&(channels * 2).to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.resize(44 + data_len as usize, 0);
        bytes
    }

    #[test]
    fn rejects_unsupported_headers_before_decoding() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("impulse.wav");
        for (channels, rate) in [(64, 48_000), (2, 4_000), (2, 400_000), (3, 48_000)] {
            std::fs::write(&path, wav(channels, rate)).unwrap();
            assert!(
                matches!(load_ir(&path, 48_000), Err(IrError::InvalidHeader)),
                "channels={channels}, rate={rate}"
            );
        }
        std::fs::write(&path, wav(2, 48_000)).unwrap();
        assert_eq!(load_ir(&path, 48_000).unwrap().frames(), 4);
        assert!(matches!(
            load_ir_with_limit(&path, 48_000, 7),
            Err(IrError::TooLarge)
        ));
    }

    #[test]
    fn bounds_source_and_resampled_sample_counts() {
        let mut info = SfInfo {
            frames: 80_000,
            samplerate: 8_000,
            channels: 14,
            format: 0,
            sections: 0,
            seekable: 0,
        };
        assert!(matches!(
            validate_header(&info, 384_000, MAX_IR_SAMPLES),
            Err(IrError::TooLarge)
        ));
        info.frames = 80_001;
        assert!(matches!(
            validate_header(&info, 48_000, MAX_IR_SAMPLES),
            Err(IrError::TooLong)
        ));
        info.frames = 80_000;
        info.samplerate = 384_000;
        assert!(matches!(
            validate_header(&info, 384_000, 100),
            Err(IrError::TooLarge)
        ));
    }
}
