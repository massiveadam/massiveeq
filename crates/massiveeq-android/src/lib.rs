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

/// Audio thread: `input` holds `samples` interleaved stereo i16 values,
/// `output` receives float samples. Both are direct, native-order buffers.
/// Returns the float samples written, or -1 on error.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineProcess(
    mut env: EnvUnowned,
    _class: JClass,
    handle: jlong,
    input: JByteBuffer,
    output_buffer: JByteBuffer,
    samples: jint,
) -> jint {
    // `with_env` adds no JNI frame, only a panic guard, so the audio thread
    // pays nothing extra.
    with_env(&mut env, -1, |env| {
        process(env, handle, &input, &output_buffer, samples)
    })
}

fn process(
    env: &Env,
    handle: jlong,
    input: &JByteBuffer,
    output_buffer: &JByteBuffer,
    samples: jint,
) -> jint {
    std::panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(engine) = engine_ref(handle) else {
            return -1;
        };
        let (Ok(input_ptr), Ok(input_len), Ok(output_ptr), Ok(output_len)) = (
            env.get_direct_buffer_address(input),
            env.get_direct_buffer_capacity(input),
            env.get_direct_buffer_address(output_buffer),
            env.get_direct_buffer_capacity(output_buffer),
        ) else {
            return -1;
        };
        if !(input_ptr as usize).is_multiple_of(2) || !(output_ptr as usize).is_multiple_of(4) {
            return -1;
        }
        let samples = (samples.max(0) as usize).min(input_len / 2);
        // SAFETY: both buffers are direct, aligned (checked above) and sized by
        // their capacity; the Java side keeps them alive for the call.
        let input = unsafe { std::slice::from_raw_parts(input_ptr as *const i16, samples) };
        let output =
            unsafe { std::slice::from_raw_parts_mut(output_ptr as *mut f32, output_len / 4) };
        match engine.process(input, output) {
            Ok(written) => written as jint,
            Err(_) => -1,
        }
    }))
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
