//! Impulse-response validation, decoding (app process), and raw PCM transfer
//! format (engine process).
//!
//! Only the sandboxed app process invokes `libsndfile` via [`decode_ir_file`].
//! The engine process only reads the validated raw-float format written by
//! [`write_decoded_ir`] and never parses container audio formats.

use massiveeq_core::ImpulseLayout;
use std::{
    ffi::{CStr, CString, c_char, c_int, c_long, c_void},
    fs::{self, File},
    io::{BufReader, BufWriter, Read, Write},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use thiserror::Error;

const SFM_READ: c_int = 0x10;
const SRC_SINC_BEST_QUALITY: c_int = 0;

/// Maximum input audio file size accepted before calling libsndfile (64 MiB).
pub const MAX_IR_FILE_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum channel count accepted (14-channel HeSuVi is the widest supported layout).
pub const MAX_IR_CHANNELS: usize = 14;
/// Maximum total decoded f32 samples across all channels (64 MiB of f32).
pub const MAX_IR_SAMPLES: usize = 16_000_000;
pub const MIN_IR_SAMPLE_RATE: u32 = 8_000;
pub const MAX_IR_SAMPLE_RATE: u32 = 384_000;
pub const MAX_IR_DURATION_SECS: f64 = 10.0;

/// Header magic for decoded raw-float impulse responses passed to the engine.
pub const DECODED_MAGIC: &[u8; 4] = b"MEIR";
pub const DECODED_VERSION: u32 = 1;
pub const DECODED_HEADER_BYTES: usize = 20;
pub const MAX_DECODED_BYTES: u64 = DECODED_HEADER_BYTES as u64 + (MAX_IR_SAMPLES as u64) * 4;

/// Sony Wave64 RIFF GUID (`riff` + UUID suffix).
const W64_RIFF_GUID: [u8; 16] = [
    0x72, 0x69, 0x66, 0x66, 0x2e, 0x91, 0xcf, 0x11, 0xa5, 0xd6, 0x28, 0xdb, 0x04, 0xc1, 0x00, 0x00,
];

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
    fn sf_open(path: *const c_char, mode: c_int, info: *mut SfInfo) -> *mut c_void;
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
    #[error("could not read impulse response {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("impulse response is not a regular file: {0}")]
    NotRegularFile(PathBuf),
    #[error("impulse response file exceeds the {} MiB limit", MAX_IR_FILE_BYTES / (1024 * 1024))]
    FileTooLarge,
    #[error("unsupported impulse response format (expected WAV, W64, AIFF, or CAF)")]
    UnsupportedFormat,
    #[error("could not open impulse response {path}: {message}")]
    Open { path: PathBuf, message: String },
    #[error("could not decode impulse response {path}: {message}")]
    Decode { path: PathBuf, message: String },
    #[error(
        "impulse response sample rate {0} Hz is outside {MIN_IR_SAMPLE_RATE}..={MAX_IR_SAMPLE_RATE} Hz"
    )]
    InvalidRate(u32),
    #[error("unsupported impulse response channel count {0}")]
    UnsupportedChannels(usize),
    #[error("impulse response is empty")]
    Empty,
    #[error("impulse response is longer than 10 seconds")]
    TooLong,
    #[error("impulse response exceeds the decoded sample limit")]
    TooManySamples,
    #[error("impulse response contains a non-finite sample")]
    NonFinite,
    #[error("invalid decoded impulse response data")]
    InvalidDecodedData,
    #[error("impulse response resampling failed: {0}")]
    Resample(String),
}

/// Decoded interleaved floating-point impulse response.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedIr {
    pub sample_rate: u32,
    pub channels: u32,
    pub samples: Vec<f32>,
}

impl DecodedIr {
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }
}

/// Allow-list check on file magic bytes before handing a file to libsndfile.
/// Accepts RIFF/WAVE, RF64/WAVE, Sony Wave64 (W64), AIFF/AIFC, and CAF.
pub fn is_allowed_header(header: &[u8]) -> bool {
    let is_wav = header.len() >= 12
        && (&header[0..4] == b"RIFF" || &header[0..4] == b"RF64")
        && &header[8..12] == b"WAVE";
    let is_w64 = header.len() >= 16 && header[0..16] == W64_RIFF_GUID;
    let is_aiff = header.len() >= 12
        && &header[0..4] == b"FORM"
        && (&header[8..12] == b"AIFF" || &header[8..12] == b"AIFC");
    let is_caf = header.len() >= 4 && &header[0..4] == b"caff";
    is_wav || is_w64 || is_aiff || is_caf
}

fn validate_metadata(sample_rate: u32, channels: usize, frames: usize) -> Result<usize, IrError> {
    if !(MIN_IR_SAMPLE_RATE..=MAX_IR_SAMPLE_RATE).contains(&sample_rate) {
        return Err(IrError::InvalidRate(sample_rate));
    }
    if channels == 0
        || channels > MAX_IR_CHANNELS
        || ImpulseLayout::from_channels(channels).is_none()
    {
        return Err(IrError::UnsupportedChannels(channels));
    }
    if frames == 0 {
        return Err(IrError::Empty);
    }
    if frames as f64 / sample_rate as f64 > MAX_IR_DURATION_SECS {
        return Err(IrError::TooLong);
    }
    let total = frames
        .checked_mul(channels)
        .ok_or(IrError::TooManySamples)?;
    if total > MAX_IR_SAMPLES {
        return Err(IrError::TooManySamples);
    }
    Ok(total)
}

/// Validates header, size, and metadata, then decodes an audio file to raw
/// interleaved `f32` samples. Intended for the sandboxed app process only.
pub fn decode_ir_file(path: &Path) -> Result<DecodedIr, IrError> {
    let meta = fs::metadata(path).map_err(|source| IrError::Io {
        path: path.to_owned(),
        source,
    })?;
    if !meta.is_file() {
        return Err(IrError::NotRegularFile(path.to_owned()));
    }
    if meta.len() > MAX_IR_FILE_BYTES {
        return Err(IrError::FileTooLarge);
    }
    if meta.len() < 4 {
        return Err(IrError::UnsupportedFormat);
    }
    let mut header = [0u8; 16];
    let header_len = {
        let mut file = File::open(path).map_err(|source| IrError::Io {
            path: path.to_owned(),
            source,
        })?;
        file.read(&mut header).map_err(|source| IrError::Io {
            path: path.to_owned(),
            source,
        })?
    };
    if !is_allowed_header(&header[..header_len]) {
        return Err(IrError::UnsupportedFormat);
    }

    let c_path = CString::new(path.as_os_str().as_bytes()).map_err(|_| IrError::Open {
        path: path.to_owned(),
        message: "path contains a NUL byte".into(),
    })?;
    let mut info = SfInfo {
        frames: 0,
        samplerate: 0,
        channels: 0,
        format: 0,
        sections: 0,
        seekable: 0,
    };
    // SAFETY: c_path and info are valid for the duration of the call.
    let handle = unsafe { sf_open(c_path.as_ptr(), SFM_READ, &mut info) };
    if handle.is_null() {
        return Err(IrError::Open {
            path: path.to_owned(),
            message: sndfile_error(handle),
        });
    }
    let result = (|| {
        if info.samplerate <= 0 {
            return Err(IrError::InvalidRate(0));
        }
        if info.channels <= 0 {
            return Err(IrError::UnsupportedChannels(0));
        }
        if info.frames <= 0 {
            return Err(IrError::Empty);
        }
        let sample_rate = info.samplerate as u32;
        let channels = info.channels as usize;
        let frames = usize::try_from(info.frames).map_err(|_| IrError::TooManySamples)?;
        let total = validate_metadata(sample_rate, channels, frames)?;
        let mut samples = vec![0.0_f32; total];
        // SAFETY: buffer is sized for `info.frames` interleaved frames.
        let read = unsafe { sf_readf_float(handle, samples.as_mut_ptr(), info.frames) };
        if read != info.frames {
            return Err(IrError::Decode {
                path: path.to_owned(),
                message: sndfile_error(handle),
            });
        }
        if !samples.iter().all(|sample| sample.is_finite()) {
            return Err(IrError::NonFinite);
        }
        Ok(DecodedIr {
            sample_rate,
            channels: channels as u32,
            samples,
        })
    })();
    // SAFETY: handle came from sf_open and has not been closed.
    let _ = unsafe { sf_close(handle) };
    result
}

/// Writes a decoded impulse response in the raw-float transfer format.
pub fn write_decoded_ir(path: &Path, ir: &DecodedIr) -> Result<(), IrError> {
    let channels = ir.channels as usize;
    let frames = ir.frames();
    let total = validate_metadata(ir.sample_rate, channels, frames)?;
    if ir.samples.len() != total {
        return Err(IrError::InvalidDecodedData);
    }
    if !ir.samples.iter().all(|sample| sample.is_finite()) {
        return Err(IrError::NonFinite);
    }
    let frames_u32 = u32::try_from(frames).map_err(|_| IrError::TooManySamples)?;
    let file = File::create(path).map_err(|source| IrError::Io {
        path: path.to_owned(),
        source,
    })?;
    let mut writer = BufWriter::new(file);
    let write_all = |writer: &mut BufWriter<File>, bytes: &[u8]| {
        writer.write_all(bytes).map_err(|source| IrError::Io {
            path: path.to_owned(),
            source,
        })
    };
    write_all(&mut writer, DECODED_MAGIC)?;
    write_all(&mut writer, &DECODED_VERSION.to_le_bytes())?;
    write_all(&mut writer, &ir.sample_rate.to_le_bytes())?;
    write_all(&mut writer, &ir.channels.to_le_bytes())?;
    write_all(&mut writer, &frames_u32.to_le_bytes())?;
    for sample in &ir.samples {
        write_all(&mut writer, &sample.to_le_bytes())?;
    }
    writer.flush().map_err(|source| IrError::Io {
        path: path.to_owned(),
        source,
    })
}

/// Decodes an audio file and writes the validated raw-float format to `output`.
pub fn decode_ir_to_file(input: &Path, output: &Path) -> Result<(), IrError> {
    let decoded = decode_ir_file(input)?;
    write_decoded_ir(output, &decoded)
}

/// Reads a pre-decoded raw-float impulse response without invoking libsndfile.
pub fn read_decoded_ir(path: &Path) -> Result<DecodedIr, IrError> {
    let meta = fs::metadata(path).map_err(|source| IrError::Io {
        path: path.to_owned(),
        source,
    })?;
    if !meta.is_file() {
        return Err(IrError::NotRegularFile(path.to_owned()));
    }
    let file_len = meta.len();
    if file_len < DECODED_HEADER_BYTES as u64 {
        return Err(IrError::InvalidDecodedData);
    }
    if file_len > MAX_DECODED_BYTES {
        return Err(IrError::TooManySamples);
    }
    let file = File::open(path).map_err(|source| IrError::Io {
        path: path.to_owned(),
        source,
    })?;
    let mut reader = BufReader::new(file);
    let mut header = [0u8; DECODED_HEADER_BYTES];
    reader
        .read_exact(&mut header)
        .map_err(|source| IrError::Io {
            path: path.to_owned(),
            source,
        })?;
    if &header[0..4] != DECODED_MAGIC {
        return Err(IrError::InvalidDecodedData);
    }
    let version = u32::from_le_bytes(header[4..8].try_into().unwrap());
    if version != DECODED_VERSION {
        return Err(IrError::InvalidDecodedData);
    }
    let sample_rate = u32::from_le_bytes(header[8..12].try_into().unwrap());
    let channels = u32::from_le_bytes(header[12..16].try_into().unwrap());
    let frames = u32::from_le_bytes(header[16..20].try_into().unwrap()) as usize;
    let total = validate_metadata(sample_rate, channels as usize, frames)?;
    let expected_bytes = DECODED_HEADER_BYTES as u64 + (total as u64) * 4;
    if file_len != expected_bytes {
        return Err(IrError::InvalidDecodedData);
    }
    let mut raw = vec![0u8; total * 4];
    reader.read_exact(&mut raw).map_err(|source| IrError::Io {
        path: path.to_owned(),
        source,
    })?;
    let mut samples = Vec::with_capacity(total);
    let (chunks, remainder) = raw.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(IrError::InvalidDecodedData);
    }
    for &chunk in chunks {
        let sample = f32::from_le_bytes(chunk);
        if !sample.is_finite() {
            return Err(IrError::NonFinite);
        }
        samples.push(sample);
    }
    Ok(DecodedIr {
        sample_rate,
        channels,
        samples,
    })
}

/// Resamples a decoded IR if needed and returns planar per-channel vectors.
pub fn resample_and_deinterleave(
    ir: &DecodedIr,
    target_rate: u32,
) -> Result<Vec<Vec<f32>>, IrError> {
    if !(MIN_IR_SAMPLE_RATE..=MAX_IR_SAMPLE_RATE).contains(&target_rate) {
        return Err(IrError::InvalidRate(target_rate));
    }
    let channels = ir.channels as usize;
    let frames = ir.frames();
    let total = validate_metadata(ir.sample_rate, channels, frames)?;
    if ir.samples.len() != total {
        return Err(IrError::InvalidDecodedData);
    }
    let resampled = if ir.sample_rate == target_rate {
        ir.samples.clone()
    } else {
        resample_interleaved(&ir.samples, channels, ir.sample_rate, target_rate)?
    };
    if !resampled.iter().all(|sample| sample.is_finite()) {
        return Err(IrError::NonFinite);
    }
    let mut planar = vec![Vec::with_capacity(resampled.len() / channels); channels];
    for frame in resampled.chunks_exact(channels) {
        for (channel, sample) in planar.iter_mut().zip(frame) {
            channel.push(*sample);
        }
    }
    Ok(planar)
}

fn resample_interleaved(
    input: &[f32],
    channels: usize,
    source_rate: u32,
    target_rate: u32,
) -> Result<Vec<f32>, IrError> {
    let input_frames = input.len() / channels;
    let ratio = target_rate as f64 / source_rate as f64;
    let output_frames = ((input_frames as f64 * ratio).ceil() as usize + 256).max(1);
    let total_out = output_frames
        .checked_mul(channels)
        .ok_or(IrError::TooManySamples)?;
    if total_out > MAX_IR_SAMPLES {
        return Err(IrError::TooManySamples);
    }
    let mut output = vec![0.0_f32; total_out];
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
            let output = resample_interleaved(&stereo, 2, from, to).unwrap();
            for (channel, expected) in [(0, 1.0), (1, 0.5)] {
                let gain = output.iter().skip(channel).step_by(2).sum::<f32>();
                assert!(
                    (gain - expected).abs() < 0.01 * expected,
                    "{from} -> {to} Hz: DC gain {gain}, expected {expected}"
                );
            }
        }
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
        out.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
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
    fn header_allowlist_accepts_supported_and_rejects_others() {
        assert!(is_allowed_header(b"RIFF\x00\x00\x00\x00WAVEfmt "));
        assert!(is_allowed_header(b"RF64\x00\x00\x00\x00WAVEds64"));
        assert!(is_allowed_header(&W64_RIFF_GUID));
        assert!(is_allowed_header(b"FORM\x00\x00\x00\x00AIFFCOMM"));
        assert!(is_allowed_header(b"FORM\x00\x00\x00\x00AIFCCOMM"));
        assert!(is_allowed_header(b"caff\x00\x01\x00\x00"));

        assert!(!is_allowed_header(b"fLaC\x00\x00\x00\x22\x10\x00\x10\x00"));
        assert!(!is_allowed_header(b"OggS\x00\x02\x00\x00\x00\x00\x00\x00"));
        assert!(!is_allowed_header(
            b"\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00"
        ));
        assert!(!is_allowed_header(b"RIFF\x00\x00\x00\x00AVI "));
        assert!(!is_allowed_header(b"FORM\x00\x00\x00\x00ILBM"));
        assert!(!is_allowed_header(b"caf"));
    }

    #[test]
    fn decode_rejects_disallowed_format_and_unsupported_channels() {
        let dir = tempfile::tempdir().unwrap();

        let bad_magic = dir.path().join("bad.wav");
        fs::write(&bad_magic, b"OggSnotallowed1234567890").unwrap();
        assert!(matches!(
            decode_ir_file(&bad_magic),
            Err(IrError::UnsupportedFormat)
        ));

        let bad_channels = dir.path().join("3ch.wav");
        fs::write(&bad_channels, make_wav(48_000, 3, &[0.5, 0.25, -0.25])).unwrap();
        assert!(matches!(
            decode_ir_file(&bad_channels),
            Err(IrError::UnsupportedChannels(3))
        ));
    }

    #[test]
    fn decode_and_raw_transfer_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("ir.wav");
        let raw = dir.path().join("ir.meir");
        let samples = vec![1.0_f32, 0.5, -0.25, 0.125];
        fs::write(&wav, make_wav(48_000, 2, &samples)).unwrap();

        decode_ir_to_file(&wav, &raw).unwrap();
        let loaded = read_decoded_ir(&raw).unwrap();
        assert_eq!(loaded.sample_rate, 48_000);
        assert_eq!(loaded.channels, 2);
        assert_eq!(loaded.samples, samples);

        // Engine reader must reject raw WAV files directly (never invoke libsndfile).
        assert!(matches!(
            read_decoded_ir(&wav),
            Err(IrError::InvalidDecodedData)
        ));
    }

    #[test]
    fn read_decoded_ir_rejects_truncated_and_non_finite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.meir");

        // Truncated payload
        let mut bad = Vec::new();
        bad.extend_from_slice(DECODED_MAGIC);
        bad.extend_from_slice(&DECODED_VERSION.to_le_bytes());
        bad.extend_from_slice(&48_000u32.to_le_bytes());
        bad.extend_from_slice(&2u32.to_le_bytes());
        bad.extend_from_slice(&4u32.to_le_bytes());
        bad.extend_from_slice(&0.0f32.to_le_bytes());
        fs::write(&path, &bad).unwrap();
        assert!(matches!(
            read_decoded_ir(&path),
            Err(IrError::InvalidDecodedData)
        ));

        // Non-finite sample
        let mut nan_file = Vec::new();
        nan_file.extend_from_slice(DECODED_MAGIC);
        nan_file.extend_from_slice(&DECODED_VERSION.to_le_bytes());
        nan_file.extend_from_slice(&48_000u32.to_le_bytes());
        nan_file.extend_from_slice(&1u32.to_le_bytes());
        nan_file.extend_from_slice(&1u32.to_le_bytes());
        nan_file.extend_from_slice(&f32::NAN.to_le_bytes());
        fs::write(&path, &nan_file).unwrap();
        assert!(matches!(read_decoded_ir(&path), Err(IrError::NonFinite)));
    }
}
