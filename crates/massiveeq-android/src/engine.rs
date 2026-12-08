//! The real-time engine the Shizuku service runs: 16-bit loopback capture in,
//! the shared `AudioEngine` (crossfades, limiter) in the middle, float out.

use massiveeq_core::parse_text;
use massiveeq_dsp::{
    AudioEngine, CompileOptions, CompiledProfile, LatestProcessor, ProfileProcessor,
    compile_bypass_with_gain, compile_profile, perceived_output_level_db, widen_input,
};
use rtrb::{Consumer, RingBuffer};
use std::{
    cell::UnsafeCell,
    path::PathBuf,
    sync::{Arc, Mutex, atomic::AtomicU32},
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("{0}")]
    Compile(#[from] massiveeq_dsp::CompileError),
    #[error("{0}")]
    Process(#[from] massiveeq_dsp::ProcessError),
    #[error("profile has errors: {0}")]
    Profile(String),
}

/// What to play.
pub enum Program<'a> {
    /// No processing at all.
    Off,
    Profile {
        text: &'a str,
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
    audio: UnsafeCell<AudioSide>,
}

struct AudioSide {
    engine: AudioEngine,
    input: Vec<f32>,
}

// SAFETY: `audio` is only touched from `process`, which the caller runs on a
// single audio thread; `control` is behind a mutex.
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
        );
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
            audio: UnsafeCell::new(AudioSide {
                engine,
                input: vec![0.0; capacity],
            }),
        })
    }

    /// Control thread: compile `program` and crossfade to it.
    pub fn load(&self, program: Program<'_>) -> Result<(), EngineError> {
        let compiled = self.compile(program)?;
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
                let document = parse_text("", text);
                if !document.is_activatable() {
                    let message = document
                        .diagnostics
                        .iter()
                        .map(|d| format!("line {}: {}", d.line, d.message))
                        .collect::<Vec<_>>()
                        .join("; ");
                    return Err(EngineError::Profile(message));
                }
                let options = CompileOptions {
                    sample_rate: self.sample_rate,
                    quantum: self.quantum,
                    output_channels: self.channels,
                    manual_trim_db: trim_db,
                    profile_dir,
                };
                let active = compile_profile(&document, &options)?;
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
    /// Returns the samples written. Allocation-free.
    ///
    /// # Safety
    /// Only one thread may call this at a time.
    pub unsafe fn process(&self, input: &[i16], output: &mut [f32]) -> usize {
        // SAFETY: the caller guarantees a single audio thread.
        let audio = unsafe { &mut *self.audio.get() };
        let samples = input.len().min(audio.input.len()).min(output.len());
        let samples = samples - samples % self.channels as usize;
        for (target, source) in audio.input[..samples].iter_mut().zip(input) {
            *target = *source as f32 * (1.0 / 32768.0);
        }
        let processed = audio.engine.process(&audio.input[..samples]);
        let written = processed.len().min(output.len());
        output[..written].copy_from_slice(&processed[..written]);
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(engine: &Engine, input: &[i16], blocks: usize) -> Vec<f32> {
        let mut output = vec![0.0; input.len()];
        let mut last = Vec::new();
        for _ in 0..blocks {
            let written = unsafe { engine.process(input, &mut output) };
            last = output[..written].to_vec();
        }
        last
    }

    #[test]
    fn off_passes_audio_through_unchanged() {
        let engine = Engine::new(48_000, 256).unwrap();
        let input = vec![8192_i16; 512];
        let output = run(&engine, &input, 2);
        assert!(output.iter().all(|sample| (*sample - 0.25).abs() < 1e-6));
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
}
