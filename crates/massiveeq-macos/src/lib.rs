mod playback;
mod sync;

use massiveeq_dsp::{
    AudioEngine, LatestProcessor, ProfileProcessor,
    tone::{Band, Ears, Generator, Shared, Signal, ToneSettings},
};
use playback::processor;
use std::{
    ffi::{CStr, CString, c_char},
    panic::catch_unwind,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

fn owned_string(value: String) -> *mut c_char {
    CString::new(value.replace('\0', "\\0"))
        .expect("embedded NULs escaped")
        .into_raw()
}

unsafe fn string<'a>(value: *const c_char) -> Result<&'a str, String> {
    if value.is_null() {
        return Err("missing argument".into());
    }
    // SAFETY: The caller supplies a live, NUL-terminated C string.
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .map_err(|error| error.to_string())
}

/// # Safety
/// All arguments must point to live, NUL-terminated strings. Free the returned
/// string using `meq_string_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_library(path: *const c_char, request: *const c_char) -> *mut c_char {
    let response = catch_unwind(|| {
        // SAFETY: The caller supplies C strings for this call.
        match unsafe { (string(path), string(request)) } {
            (Ok(path), Ok(request)) => massiveeq_core::profile_api::handle_with_analysis(
                path,
                path,
                request,
                Some(playback::analyze),
            ),
            _ => r#"{"error":"invalid library request"}"#.into(),
        }
    })
    .unwrap_or_else(|_| r#"{"error":"internal library error"}"#.into());
    owned_string(response)
}

/// # Safety
/// Strings must remain live for this call; token may be null. The callback and
/// its context must remain live and must not unwind. Call off the main thread
/// and serialize with other sync requests and library writes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_sync(
    path: *const c_char,
    request: *const c_char,
    token: *const c_char,
    context: *mut std::ffi::c_void,
    store_token: unsafe extern "C" fn(*mut std::ffi::c_void, *const c_char) -> bool,
) -> *mut c_char {
    let response = catch_unwind(|| {
        // SAFETY: The caller supplies live C strings for this call.
        let parsed = unsafe {
            (
                string(path),
                string(request),
                if token.is_null() {
                    Ok(None)
                } else {
                    string(token).map(Some)
                },
            )
        };
        match parsed {
            (Ok(path), Ok(request), Ok(token)) => sync::handle(path, request, token, |token| {
                let token = token
                    .map(CString::new)
                    .transpose()
                    .map_err(|_| "invalid sync credential".to_owned())?;
                // SAFETY: The caller's callback and context remain live for this call.
                if unsafe {
                    store_token(
                        context,
                        token.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
                    )
                } {
                    Ok(())
                } else {
                    Err("could not store the sync credential in Keychain".into())
                }
            }),
            _ => r#"{"error":"invalid sync request"}"#.into(),
        }
    })
    .unwrap_or_else(|_| r#"{"error":"internal sync error"}"#.into());
    owned_string(response)
}

/// # Safety
/// Pass a pointer returned by this bridge exactly once, or null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_string_free(value: *mut c_char) {
    if !value.is_null() {
        // SAFETY: Ownership is returned by the caller.
        drop(unsafe { CString::from_raw(value) });
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn meq_is_volume_jump(previous: f64, next: f64) -> bool {
    massiveeq_core::is_volume_jump(previous, next)
}

pub struct Control {
    updates: Arc<LatestProcessor>,
    retired: rtrb::Consumer<Box<ProfileProcessor>>,
    sample_rate: u32,
    quantum: u32,
    tone: Arc<Shared>,
    effective_gain: f64,
    held_gain: Option<f64>,
}

pub struct Audio {
    engine: AudioEngine,
    tone: Arc<Shared>,
    generator: Generator,
    mixed: Vec<f32>,
}

/// # Safety
/// String and out-parameter pointers must be valid for the duration of this
/// call. The two returned handles are owned independently by the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_engine_create(
    request: *const c_char,
    sample_rate: u32,
    quantum: u32,
    control: *mut *mut Control,
    audio: *mut *mut Audio,
) -> *mut c_char {
    let result = catch_unwind(|| {
        if !(8_000..=384_000).contains(&sample_rate) || !(16..=16_384).contains(&quantum) {
            return Err("Unsupported audio sample rate or buffer size.".into());
        }
        // SAFETY: The caller supplies C strings and writable out parameters.
        let (initial, effective_gain) =
            unsafe { processor(string(request)?, sample_rate, quantum, None) }?;
        let updates = Arc::new(LatestProcessor::default());
        let (producer, retired) = rtrb::RingBuffer::new(8);
        let engine = AudioEngine::new(
            initial,
            updates.clone(),
            producer,
            Arc::new(AtomicU32::new(sample_rate)),
            sample_rate,
        );
        let tone = Arc::new(Shared::new(ToneSettings {
            signal: Signal::Sine,
            band: Band::Full,
            ears: Ears::Both,
            frequency: 1000.0,
            level_db: -36.0,
            sweep: None,
        }));
        tone.muted.store(true, Ordering::Relaxed);
        let state = Control {
            tone: tone.clone(),
            updates,
            retired,
            sample_rate,
            quantum,
            effective_gain,
            held_gain: None,
        };
        Ok((
            state,
            Audio {
                engine,
                tone,
                generator: Generator::new(sample_rate),
                mixed: vec![0.0; quantum as usize * 2],
            },
        ))
    });
    match result {
        Ok(Ok((state, engine))) => {
            // SAFETY: The caller provides live, writable pointers for the handles.
            unsafe {
                *control = Box::into_raw(Box::new(state));
                *audio = Box::into_raw(Box::new(engine));
            }
            ptr::null_mut()
        }
        Ok(Err(error)) => owned_string(error),
        Err(_) => owned_string("internal audio engine error".into()),
    }
}

/// # Safety
/// The request must point to a live, NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_engine_validate(
    request: *const c_char,
    sample_rate: u32,
    quantum: u32,
) -> *mut c_char {
    let result = catch_unwind(|| {
        // SAFETY: The caller supplies a C string for this call.
        processor(unsafe { string(request)? }, sample_rate, quantum, None).map(|_| ())
    });
    match result {
        Ok(Ok(())) => ptr::null_mut(),
        Ok(Err(error)) => owned_string(error),
        Err(_) => owned_string("internal audio engine error".into()),
    }
}

/// # Safety
/// Use the live control handle from one control thread. String pointers must
/// remain valid for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_engine_update(
    control: *mut Control,
    request: *const c_char,
) -> *mut c_char {
    if control.is_null() {
        return owned_string("missing audio control handle".into());
    }
    // SAFETY: The caller exclusively owns this control handle.
    let control = unsafe { &mut *control };
    let sample_rate = control.sample_rate;
    let quantum = control.quantum;
    let next = catch_unwind(|| {
        // SAFETY: The caller supplies C strings for this call.
        unsafe { processor(string(request)?, sample_rate, quantum, control.held_gain) }
    });
    match next {
        Ok(Ok((next, gain))) => {
            control.effective_gain = gain;
            while control.retired.pop().is_ok() {}
            control.updates.publish(next);
            ptr::null_mut()
        }
        Ok(Err(error)) => owned_string(error),
        Err(_) => owned_string("internal audio engine error".into()),
    }
}

/// # Safety
/// Call on the single control thread with a live handle. The settings string
/// contains a tone or JSON null. The playback request remains valid for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_engine_tone(
    control: *mut Control,
    settings: *const c_char,
    playback: *const c_char,
) -> *mut c_char {
    if control.is_null() {
        return owned_string("missing audio control handle".into());
    }
    // SAFETY: The caller exclusively owns this control handle.
    let control = unsafe { &mut *control };
    let result = catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: The two strings remain live for this call.
        let tone: Option<ToneSettings> = serde_json::from_str(unsafe { string(settings)? })
            .map_err(|error| error.to_string())?;
        let held = tone.map(|_| control.held_gain.unwrap_or(control.effective_gain));
        if tone.is_none() {
            control.tone.muted.store(true, Ordering::Release);
        }
        if held != control.held_gain {
            let (next, gain) = processor(
                unsafe { string(playback)? },
                control.sample_rate,
                control.quantum,
                held,
            )?;
            while control.retired.pop().is_ok() {}
            control.updates.publish(next);
            control.held_gain = held;
            control.effective_gain = gain;
        }
        if let Some(tone) = tone {
            control.tone.store(tone.clamped());
            control.tone.muted.store(false, Ordering::Release);
        }
        Ok::<(), String>(())
    }));
    match result {
        Ok(Ok(())) => ptr::null_mut(),
        Ok(Err(error)) => owned_string(error),
        Err(_) => owned_string("internal tone error".into()),
    }
}

/// # Safety
/// Only the real-time thread may access the live audio handle. Input and output
/// must be disjoint buffers with room for `frames * 2` floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_engine_process(
    audio: *mut Audio,
    input: *const f32,
    output: *mut f32,
    frames: u32,
) -> bool {
    let count = frames as usize * 2;
    if output.is_null() || count == 0 {
        return false;
    }
    // SAFETY: The caller supplies a writable stereo output buffer.
    let output = unsafe { std::slice::from_raw_parts_mut(output, count) };
    process_or_silence(output, |output| {
        if audio.is_null() || input.is_null() {
            return false;
        }
        // SAFETY: The caller owns this handle and supplies disjoint stereo buffers.
        let input = unsafe { std::slice::from_raw_parts(input, count) };
        // SAFETY: The render callback exclusively owns the audio state.
        let audio = unsafe { &mut *audio };
        let muted = audio.tone.muted.load(Ordering::Acquire);
        let input = if !muted || audio.generator.audible() {
            let Some(mixed) = audio.mixed.get_mut(..count) else {
                return false;
            };
            audio
                .generator
                .fill(audio.tone.load(), audio.tone.sweep(), muted, mixed);
            for (sample, music) in mixed.iter_mut().zip(input) {
                *sample += music;
            }
            mixed
        } else {
            input
        };
        audio.engine.process_into(input, output)
    })
}

/// # Safety
/// The render callback exclusively owns the audio handle and supplies four
/// disjoint planes of `frames` floats. The caller clears both outputs on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_engine_process_planar(
    audio: *mut Audio,
    left: *const f32,
    right: *const f32,
    out_left: *mut f32,
    out_right: *mut f32,
    frames: u32,
) -> bool {
    let n = frames as usize;
    if n == 0
        || audio.is_null()
        || left.is_null()
        || right.is_null()
        || out_left.is_null()
        || out_right.is_null()
    {
        return false;
    }
    catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: non-null, disjoint buffers and exclusive Audio per contract.
        let (audio, l, r, x, y) = unsafe {
            (
                &mut *audio,
                std::slice::from_raw_parts(left, n),
                std::slice::from_raw_parts(right, n),
                std::slice::from_raw_parts_mut(out_left, n),
                std::slice::from_raw_parts_mut(out_right, n),
            )
        };
        let muted = audio.tone.muted.load(Ordering::Acquire);
        if muted && !audio.generator.audible() {
            return audio.engine.process_planar_into(&[l, r], &mut [x, y]);
        }
        let Some(mixed) = audio.mixed.get_mut(..2 * n) else {
            return false;
        };
        audio
            .generator
            .fill(audio.tone.load(), audio.tone.sweep(), muted, mixed);
        for (i, pair) in mixed.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            pair[0] += l[i];
            pair[1] += r[i];
        }
        let result = audio.engine.process(mixed);
        if result.len() != 2 * n {
            return false;
        }
        for (i, pair) in result.as_chunks::<2>().0.iter().enumerate() {
            x[i] = pair[0];
            y[i] = pair[1];
        }
        true
    }))
    .unwrap_or(false)
}

fn process_or_silence(output: &mut [f32], process: impl FnOnce(&mut [f32]) -> bool) -> bool {
    let result = catch_unwind(std::panic::AssertUnwindSafe(|| process(output))).unwrap_or(false);
    if !result {
        output.fill(0.0);
    }
    result
}

/// # Safety
/// Pass a live audio handle once, after its audio callback has stopped.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_engine_audio_free(audio: *mut Audio) {
    if !audio.is_null() {
        // SAFETY: The caller returns exclusive ownership.
        drop(unsafe { Box::from_raw(audio) });
    }
}

/// # Safety
/// Pass a live control handle once, after its last update call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn meq_engine_control_free(control: *mut Control) {
    if !control.is_null() {
        // SAFETY: The caller returns exclusive ownership.
        drop(unsafe { Box::from_raw(control) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    #[test]
    fn missing_control_returns_an_error() {
        // SAFETY: Null handles are accepted and rejected before dereferencing.
        unsafe {
            let update = meq_engine_update(ptr::null_mut(), c"{}".as_ptr());
            let tone = meq_engine_tone(ptr::null_mut(), c"null".as_ptr(), c"{}".as_ptr());
            assert!(!update.is_null());
            assert!(!tone.is_null());
            meq_string_free(update);
            meq_string_free(tone);
        }
    }

    #[test]
    fn failed_render_clears_partial_output() {
        let mut output = [1.0; 8];
        assert!(!process_or_silence(&mut output, |buffer| {
            buffer[0] = 0.5;
            panic!("render failed");
        }));
        assert_eq!(output, [0.0; 8]);
        output.fill(1.0);
        assert!(!process_or_silence(&mut output, |_| false));
        assert_eq!(output, [0.0; 8]);
    }

    #[test]
    fn missing_audio_renders_silence() {
        let mut output = [1.0; 8];
        // SAFETY: The output has room for four stereo frames.
        assert!(!unsafe {
            meq_engine_process(ptr::null_mut(), ptr::null(), output.as_mut_ptr(), 4)
        });
        assert_eq!(output, [0.0; 8]);
    }

    #[test]
    fn matched_dry_and_bank_switches_use_the_same_level() {
        let sources = serde_json::json!([
            {"text": "Preamp: 0 dB", "directory": ".", "trim": -4},
            {"text": "Preamp: 0 dB", "directory": ".", "trim": -16},
        ]);
        let plan = |active| {
            serde_json::json!({"sources": sources, "matched": true, "active": active}).to_string()
        };
        let (_, a) = processor(&plan(Some(0)), 48_000, 512, None).unwrap();
        let (_, b) = processor(&plan(Some(1)), 48_000, 512, None).unwrap();
        let (_, dry) = processor(&plan(None), 48_000, 512, None).unwrap();
        assert!((a - b).abs() < 1e-6);
        assert!((a - dry).abs() < 1e-6);
        assert!(a < -15.9);
    }

    #[test]
    fn tone_runs_through_the_profile_and_stops() {
        let plan = c"{\"sources\":[{\"text\":\"Preamp: 0 dB\",\"directory\":\".\",\"trim\":-6}],\"active\":0}";
        let tone = c"{\"signal\":\"sine\",\"band\":\"full\",\"ears\":\"left\",\"frequency\":1000,\"level_db\":-36}";
        let mut audio = ptr::null_mut();
        let mut control = ptr::null_mut();
        let input = [0.0; 1024];
        let mut output = [0.0; 1024];
        // SAFETY: This test owns its two independent handles and live buffers.
        unsafe {
            assert!(
                meq_engine_create(plan.as_ptr(), 48_000, 512, &mut control, &mut audio).is_null()
            );
            assert!(meq_engine_tone(control, tone.as_ptr(), plan.as_ptr()).is_null());
            for _ in 0..24 {
                assert!(meq_engine_process(
                    audio,
                    input.as_ptr(),
                    output.as_mut_ptr(),
                    512
                ));
            }
            let peak = output
                .iter()
                .step_by(2)
                .map(|s| s.abs())
                .fold(0_f32, f32::max);
            assert!((0.007..0.009).contains(&peak));
            assert!(output.iter().skip(1).step_by(2).all(|s| *s == 0.0));
            assert!(meq_engine_tone(control, c"null".as_ptr(), plan.as_ptr()).is_null());
            for _ in 0..24 {
                assert!(meq_engine_process(
                    audio,
                    input.as_ptr(),
                    output.as_mut_ptr(),
                    512
                ));
            }
            assert!(output.iter().all(|s| s.abs() < 1e-7));
            meq_engine_audio_free(audio);
            meq_engine_control_free(control);
        }
    }

    #[test]
    fn bridge_processes_audio_and_crossfades_to_an_updated_profile() {
        let mut audio = ptr::null_mut();
        let mut control = ptr::null_mut();
        let plan = |trim| {
            CString::new(
                serde_json::json!({
                    "active": 0,
                    "sources": [{"text": "Preamp: -12 dB\n", "directory": ".", "trim": trim}],
                })
                .to_string(),
            )
            .unwrap()
        };
        let profile = plan(0.0);
        let next = plan(-12.0);
        let input = [0.25f32; 1024];
        let mut output = [0.0f32; 1024];
        // SAFETY: Handles and buffers are owned by this test.
        unsafe {
            assert!(
                meq_engine_create(profile.as_ptr(), 48_000, 512, &mut control, &mut audio)
                    .is_null()
            );
            assert!(meq_engine_process(
                audio,
                input.as_ptr(),
                output.as_mut_ptr(),
                512
            ));
            let before = output[1023];
            assert!(meq_engine_update(control, next.as_ptr()).is_null());
            assert!(meq_engine_process(
                audio,
                input.as_ptr(),
                output.as_mut_ptr(),
                512
            ));
            assert!((output[0] - before).abs() < 1e-6);
            assert!(output[1023] < 0.4 * before);
            meq_engine_audio_free(audio);
            meq_engine_control_free(control);
        }
    }
}
