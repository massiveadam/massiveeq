//! JNI bridge for the MassiveEQ Android app (`io.github.massiveadam.massiveeq.Native`).
//!
//! - `massiveeq_core::profile_api`: profile library and editor requests, JSON in and out (app process).
//! - `decodeIr`: audio file validation and decoding to raw interleaved f32 (app process).
//! - `engine*`: the real-time engine (Shizuku service or playback capture process).

pub mod engine;
pub mod ir;

use engine::{Engine, Program};
use jni::{
    Env, EnvUnowned, Outcome,
    objects::{JByteBuffer, JClass, JString},
    sys::{jboolean, jdouble, jint, jlong, jstring},
};
use std::{panic::AssertUnwindSafe, path::PathBuf};

/// Runs a native method body with a JNI `Env`. The bodies never throw: they
/// return their own error values, and `fallback` covers a JNI failure or a
/// panic that escapes them.
fn with_env<'local, T>(
    env: &mut EnvUnowned<'local>,
    fallback: T,
    body: impl FnOnce(&mut Env<'local>) -> T,
) -> T {
    match env
        .with_env(|env| Ok::<_, jni::errors::Error>(body(env)))
        .into_outcome()
    {
        Outcome::Ok(value) => value,
        Outcome::Err(_) | Outcome::Panic(_) => fallback,
    }
}

/// `None` for a null or unreadable string.
fn string(env: &Env, value: &JString) -> Option<String> {
    value.try_to_string(env).ok()
}

fn analyze(
    document: &massiveeq_core::ProfileDocument,
    directory: Option<&std::path::Path>,
    rate: f64,
    trim: f64,
    preview: bool,
) -> Result<massiveeq_core::ProfileAnalysis, String> {
    let mut document = document.clone();
    massiveeq_core::fit_to_sample_rate(&mut document, rate);
    if document.convolutions.is_empty() {
        return Ok(if preview {
            massiveeq_core::analyze_profile_preview(&document, rate, trim)
        } else {
            massiveeq_core::analyze_profile(&document, rate, trim)
        });
    }
    let mut options = massiveeq_dsp::CompileOptions::stereo(
        rate.round() as u32,
        256,
        directory.ok_or("An impulse response needs a profile directory")?,
    );
    options.manual_trim_db = trim;
    let compiled =
        massiveeq_dsp::compile_profile(&document, &options).map_err(|e| e.to_string())?;
    Ok(massiveeq_dsp::listening_analysis(compiled.analysis))
}

fn output(env: &mut Env, value: &str) -> jstring {
    env.new_string(value)
        .map(|string| string.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_library(
    mut env: EnvUnowned,
    _class: JClass,
    data_dir: JString,
    config_dir: JString,
    request: JString,
) -> jstring {
    with_env(&mut env, std::ptr::null_mut(), |env| {
        let (Some(data_dir), Some(config_dir), Some(request)) = (
            string(env, &data_dir),
            string(env, &config_dir),
            string(env, &request),
        ) else {
            return output(env, r#"{"error":"missing argument"}"#);
        };
        let response = std::panic::catch_unwind(|| {
            let _library = massiveeq_sync::local::LIBRARY_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            massiveeq_core::profile_api::handle_with_analysis(
                &data_dir,
                &config_dir,
                &request,
                Some(analyze),
            )
        })
        .unwrap_or_else(|_| r#"{"error":"internal error"}"#.to_owned());
        output(env, &response)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_sync(
    mut env: EnvUnowned,
    _class: JClass,
    data_dir: JString,
    config_dir: JString,
    request: JString,
) -> jstring {
    with_env(&mut env, std::ptr::null_mut(), |env| {
        let (Some(data_dir), Some(config_dir), Some(request)) = (
            string(env, &data_dir),
            string(env, &config_dir),
            string(env, &request),
        ) else {
            return output(env, r#"{"error":"missing argument"}"#);
        };
        let response = std::panic::catch_unwind(|| {
            massiveeq_sync::client_api::handle(&data_dir, &config_dir, "Android", &request)
        })
        .unwrap_or_else(|_| r#"{"error":"internal error"}"#.to_owned());
        output(env, &response)
    })
}

/// App process: validates and decodes an impulse response file into raw
/// interleaved float transfer format at `output_path`. Returns "" on success
/// or the error message.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_decodeIr(
    mut env: EnvUnowned,
    _class: JClass,
    input_path: JString,
    output_path: JString,
) -> jstring {
    with_env(&mut env, std::ptr::null_mut(), |env| {
        let (Some(input_path), Some(output_path)) =
            (string(env, &input_path), string(env, &output_path))
        else {
            return output(env, "missing argument");
        };
        let message = std::panic::catch_unwind(|| {
            match ir::decode_ir_to_file(&PathBuf::from(&input_path), &PathBuf::from(&output_path)) {
                Ok(()) => String::new(),
                Err(error) => error.to_string(),
            }
        })
        .unwrap_or_else(|_| "internal error".to_owned());
        output(env, &message)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineCreate(
    _env: EnvUnowned,
    _class: JClass,
    sample_rate: jint,
    quantum: jint,
) -> jlong {
    std::panic::catch_unwind(|| {
        match Engine::new(sample_rate.max(0) as u32, quantum.max(0) as u32) {
            Ok(engine) => Box::into_raw(Box::new(engine)) as jlong,
            Err(_) => 0,
        }
    })
    .unwrap_or(0)
}

/// Loads a profile (or, with a null `text`, no processing). Returns "" on
/// success or the error message.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineLoad(
    mut env: EnvUnowned,
    _class: JClass,
    handle: jlong,
    text: JString,
    profile_dir: JString,
    trim_db: jdouble,
    bypassed: jboolean,
) -> jstring {
    with_env(&mut env, std::ptr::null_mut(), |env| {
        let text = string(env, &text);
        let profile_dir = string(env, &profile_dir).unwrap_or_default();
        let message = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let Some(engine) = engine_ref(handle) else {
                return "engine not created".to_owned();
            };
            let program = match &text {
                None => Program::Off,
                Some(text) => Program::Profile {
                    text,
                    profile_dir: PathBuf::from(&profile_dir),
                    trim_db,
                    bypassed,
                },
            };
            match engine.load(program) {
                Ok(()) => String::new(),
                Err(error) => error.to_string(),
            }
        }))
        .unwrap_or_else(|_| "internal error".to_owned());
        output(env, &message)
    })
}

/// Plays, updates or renews the listening tone from `ToneSettings` JSON, or
/// with a null `settings` fades it out. Returns "" or the error message.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineTone(
    mut env: EnvUnowned,
    _class: JClass,
    handle: jlong,
    settings: JString,
) -> jstring {
    with_env(&mut env, std::ptr::null_mut(), |env| {
        let settings = string(env, &settings);
        let message = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let Some(engine) = engine_ref(handle) else {
                return "engine not created".to_owned();
            };
            match settings.as_deref().map(serde_json::from_str) {
                None => {
                    engine.set_tone(None);
                    String::new()
                }
                Some(Ok(settings)) => {
                    engine.set_tone(Some(settings));
                    String::new()
                }
                Some(Err(error)) => format!("invalid tone settings: {error}"),
            }
        }))
        .unwrap_or_else(|_| "internal error".to_owned());
        output(env, &message)
    })
}

// The pump exclusively owns these buffers until it unbinds on the same thread.
// Global references keep their storage live across JNI calls, even during GC.
struct Pump {
    _input: jni::refs::Global<JByteBuffer<'static>>,
    _output: jni::refs::Global<JByteBuffer<'static>>,
    source: *const i16,
    target: *mut f32,
    capacity: usize,
}
thread_local! { static PUMP: std::cell::RefCell<Option<Pump>> = const { std::cell::RefCell::new(None) }; }

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineBind(
    mut env: EnvUnowned,
    _class: JClass,
    input: JByteBuffer,
    output: JByteBuffer,
) -> jboolean {
    with_env(&mut env, false, |env| {
        let (Ok(src), Ok(n), Ok(dst), Ok(m)) = (
            env.get_direct_buffer_address(&input),
            env.get_direct_buffer_capacity(&input),
            env.get_direct_buffer_address(&output),
            env.get_direct_buffer_capacity(&output),
        ) else {
            return false;
        };
        let (x, y) = (src as usize, dst as usize);
        if src.is_null()
            || dst.is_null()
            || !x.is_multiple_of(2)
            || !y.is_multiple_of(4)
            || (x < y.saturating_add(m) && y < x.saturating_add(n))
        {
            return false;
        }
        let (Ok(_input), Ok(_output)) = (env.new_global_ref(input), env.new_global_ref(output))
        else {
            return false;
        };
        PUMP.set(Some(Pump {
            _input,
            _output,
            source: src.cast(),
            target: dst.cast(),
            capacity: (n / 2).min(m / 4),
        }));
        true
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineUnbind(
    _env: EnvUnowned,
    _class: JClass,
) {
    PUMP.set(None);
}

fn pump_stats(input: &[i16], output: &[f32]) -> jlong {
    let peak = output.iter().fold(0_f32, |peak, x| peak.max(x.abs()));
    ((peak.to_bits() as jlong) << 32)
        | ((input.iter().any(|&x| x != 0) as jlong) << 30)
        | output.len() as jlong
}

#[test]
fn pump_reports_signal_peak_and_count() {
    assert_eq!(pump_stats(&[0, 0], &[0., 0.]), 2);
    let stats = pump_stats(&[0, -1], &[-0.75, 0.1]);
    assert_eq!(stats as u32, (1 << 30) | 2);
    assert_eq!(f32::from_bits((stats >> 32) as u32), 0.75);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineProcess(
    _env: EnvUnowned,
    _class: JClass,
    handle: jlong,
    samples: jint,
) -> jlong {
    std::panic::catch_unwind(|| {
        PUMP.with_borrow_mut(|pump| {
            let (Some(pump), Some(engine)) = (pump, engine_ref(handle)) else {
                return -1;
            };
            let n = samples as usize;
            if n > pump.capacity || n >= 1 << 30 {
                return -1;
            }
            // SAFETY: bind checks alignment and disjoint capacities, pins both direct
            // buffers and restricts access to the owning pump between read and write.
            let input = unsafe { std::slice::from_raw_parts(pump.source, n) };
            let output = unsafe { std::slice::from_raw_parts_mut(pump.target, n) };
            match engine.process(input, output) {
                Ok(written) => pump_stats(input, &output[..written]),
                Err(_) => -1,
            }
        })
    })
    .unwrap_or(-1)
}

/// Returns the current chain latency in frames, or -1 on invalid handle/error.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineLatency(
    _env: EnvUnowned,
    _class: JClass,
    handle: jlong,
) -> jint {
    std::panic::catch_unwind(AssertUnwindSafe(|| {
        engine_ref(handle).map_or(-1, |engine| engine.latency_frames() as jint)
    }))
    .unwrap_or(-1)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineDestroy(
    _env: EnvUnowned,
    _class: JClass,
    handle: jlong,
) {
    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
        if handle != 0 {
            // SAFETY: the handle came from engineCreate and the service destroys
            // it once, after its pump thread has stopped.
            drop(unsafe { Box::from_raw(handle as *mut Engine) });
        }
    }));
}

fn engine_ref<'a>(handle: jlong) -> Option<&'a Engine> {
    // SAFETY: handles come from engineCreate and stay valid until engineDestroy.
    (handle != 0).then(|| unsafe { &*(handle as *const Engine) })
}
