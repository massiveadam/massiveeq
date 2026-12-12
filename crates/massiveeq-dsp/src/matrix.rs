//! Uniform overlap-add with one transform per input and one inverse per output.
//! A short callback revisits only the current partition. The history contribution
//! is constant until the partition closes, so this adds no buffering latency.
use crate::{CompiledProfile, ProcessError};
use fft_convolver::FFTConvolverError;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use rustfft::num_complex::Complex32;
use std::sync::Arc;

type Spectrum = Vec<Complex32>;

#[derive(Clone)]
struct Route {
    input: usize,
    kernel: Vec<Spectrum>,
}

#[derive(Clone)]
struct Input {
    samples: Vec<f32>,
    history: Vec<Spectrum>,
}

#[derive(Clone)]
struct Output {
    routes: Vec<Route>,
    past: Spectrum,
    overlap: Vec<f32>,
}

#[derive(Clone)]
pub(crate) struct MatrixConvolver {
    block: usize,
    partitions: usize,
    cursor: usize,
    filled: usize,
    inputs: Vec<Input>,
    outputs: Vec<Output>,
    forward: Arc<dyn RealToComplex<f32>>,
    inverse: Arc<dyn ComplexToReal<f32>>,
    time: Vec<f32>,
    spectrum: Spectrum,
    scratch: Spectrum,
}

impl std::fmt::Debug for MatrixConvolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MatrixConvolver")
            .field("block", &self.block)
            .field("partitions", &self.partitions)
            .finish_non_exhaustive()
    }
}

fn accumulate(sum: &mut [Complex32], input: &[Complex32], kernel: &[Complex32]) {
    for ((s, x), h) in sum.iter_mut().zip(input).zip(kernel) {
        *s += *x * *h;
    }
}

impl MatrixConvolver {
    pub(crate) fn new(profile: &CompiledProfile) -> Result<Self, ProcessError> {
        if profile.quantum == 0 {
            return Err(FFTConvolverError::BlockSizeZero.into());
        }
        let block = (profile.quantum as usize).next_power_of_two();
        let partitions = profile
            .routes
            .iter()
            .map(|r| r.kernel.impulse.len().div_ceil(block))
            .max()
            .unwrap_or(0)
            .max(1);
        let mut planner = RealFftPlanner::<f32>::new();
        let forward = planner.plan_fft_forward(2 * block);
        let inverse = planner.plan_fft_inverse(2 * block);
        let mut scratch =
            vec![Complex32::default(); forward.get_scratch_len().max(inverse.get_scratch_len())];
        let mut time = forward.make_input_vec();
        let spectrum = forward.make_output_vec();
        let count = profile
            .downmix
            .as_ref()
            .map_or(profile.input_channels as usize, Vec::len);
        let inputs = vec![
            Input {
                samples: vec![0.; block],
                history: vec![spectrum.clone(); partitions]
            };
            count
        ];
        let mut outputs = vec![
            Output {
                routes: Vec::new(),
                past: spectrum.clone(),
                overlap: vec![0.; block]
            };
            profile.channels.len()
        ];
        for route in &profile.routes {
            if route.input >= count || route.output >= outputs.len() {
                return Err(ProcessError::ChannelCountMismatch);
            }
            if route.kernel.impulse.is_empty() {
                continue;
            }
            let mut kernel = Vec::new();
            for part in route.kernel.impulse.chunks(block) {
                time.fill(0.);
                time[..part.len()].copy_from_slice(part);
                let mut bins = forward.make_output_vec();
                forward
                    .process_with_scratch(&mut time, &mut bins, &mut scratch)
                    .map_err(FFTConvolverError::from)?;
                // realfft's inverse is unnormalised; scale once, off the audio thread.
                for bin in &mut bins {
                    *bin *= 1. / (2 * block) as f32;
                }
                kernel.push(bins);
            }
            outputs[route.output].routes.push(Route {
                input: route.input,
                kernel,
            });
        }
        Ok(Self {
            block,
            partitions,
            cursor: 0,
            filled: 0,
            inputs,
            outputs,
            forward,
            inverse,
            time,
            spectrum,
            scratch,
        })
    }

    pub(crate) fn reset(&mut self) {
        self.cursor = 0;
        self.filled = 0;
        for input in &mut self.inputs {
            for bins in &mut input.history {
                bins.fill(Complex32::default());
            }
        }
        for output in &mut self.outputs {
            output.overlap.fill(0.);
        }
    }

    pub(crate) fn process<'a>(
        &mut self,
        source: impl Fn(usize) -> &'a [f32],
        sums: &mut [Vec<f32>],
        frames: usize,
    ) -> Result<(), ProcessError> {
        let mut start = 0;
        while start < frames {
            let n = (frames - start).min(self.block - self.filled);
            let end = self.filled + n;
            for (i, input) in self.inputs.iter_mut().enumerate() {
                input.samples[self.filled..end].copy_from_slice(&source(i)[start..start + n]);
                self.time[..end].copy_from_slice(&input.samples[..end]);
                self.time[end..].fill(0.);
                self.forward
                    .process_with_scratch(
                        &mut self.time,
                        &mut input.history[self.cursor],
                        &mut self.scratch,
                    )
                    .map_err(FFTConvolverError::from)?;
            }
            for (output, sum) in self.outputs.iter_mut().zip(sums.iter_mut()) {
                if self.filled == 0 {
                    output.past.fill(Complex32::default());
                    for route in &output.routes {
                        let history = &self.inputs[route.input].history;
                        for (lag, kernel) in route.kernel.iter().enumerate().skip(1) {
                            let prior = (self.cursor + self.partitions - lag) % self.partitions;
                            accumulate(&mut output.past, &history[prior], kernel);
                        }
                    }
                }
                self.spectrum.copy_from_slice(&output.past);
                for route in &output.routes {
                    accumulate(
                        &mut self.spectrum,
                        &self.inputs[route.input].history[self.cursor],
                        &route.kernel[0],
                    );
                }
                self.inverse
                    .process_with_scratch(&mut self.spectrum, &mut self.time, &mut self.scratch)
                    .map_err(FFTConvolverError::from)?;
                for (target, i) in sum[start..start + n].iter_mut().zip(self.filled..end) {
                    *target = self.time[i] + output.overlap[i];
                }
                if end == self.block {
                    output.overlap.copy_from_slice(&self.time[self.block..]);
                }
            }
            self.filled = end;
            if end == self.block {
                self.cursor = (self.cursor + 1) % self.partitions;
                self.filled = 0;
            }
            start += n;
        }
        Ok(())
    }
}
