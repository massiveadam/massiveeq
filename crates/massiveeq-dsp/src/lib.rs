//! Rate-aware, allocation-free-at-runtime DSP for MassiveEQ.

mod analysis;
mod audio_engine;
mod biquad;
mod compiler;
mod convolution;
mod dsp_volume;
mod graphic;
mod latest_processor;
mod matrix;
mod runtime;
pub mod tone;

pub use analysis::{
    ChannelResponse, CompiledAnalysis, ResponsePoint, analyze_compiled, listening_analysis,
};
pub use audio_engine::{AudioEngine, RATE_HEADROOM};
pub use biquad::{Biquad, BiquadCoefficients};
pub use compiler::{
    CompileError, CompileOptions, CompiledProfile, MatrixRoute, attenuate_for_comparison,
    compile_bypass, compile_bypass_with_gain, compile_profile, hold_output_gain,
    perceived_output_level_db, widen_input,
};
pub use convolution::{ConvolutionKernel, IrData, load_ir};
pub use dsp_volume::{DspVolume, MAX_CHANNELS};
pub use graphic::{GraphicDesign, design_graphic_eq};
pub use latest_processor::LatestProcessor;
pub use runtime::{ChannelProcessor, ProcessError, ProfileProcessor};

#[cfg(test)]
mod allocation_test_support {
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        cell::Cell,
        sync::atomic::{AtomicUsize, Ordering},
    };

    pub struct TrackingAllocator;
    thread_local! { static TRACK: Cell<bool> = const { Cell::new(false) }; }
    static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

    unsafe impl GlobalAlloc for TrackingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            TRACK.with(|track| {
                if track.get() {
                    ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
                }
            });
            // SAFETY: delegated to the system allocator with the original layout.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            TRACK.with(|track| {
                if track.get() {
                    ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
                }
            });
            // SAFETY: pointer and layout came from the system allocator.
            unsafe { System.dealloc(pointer, layout) }
        }

        unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            TRACK.with(|track| {
                if track.get() {
                    ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
                }
            });
            // SAFETY: pointer and layout came from the system allocator.
            unsafe { System.realloc(pointer, layout, size) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: TrackingAllocator = TrackingAllocator;

    pub fn begin() {
        ALLOCATIONS.store(0, Ordering::Relaxed);
        TRACK.with(|track| track.set(true));
    }

    pub fn end() -> usize {
        TRACK.with(|track| track.set(false));
        ALLOCATIONS.load(Ordering::Relaxed)
    }
}
