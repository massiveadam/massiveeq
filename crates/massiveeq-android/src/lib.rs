//! JNI bridge for the MassiveEQ Android app (`io.github.massiveadam.massiveeq.Native`).
//!
//! - `massiveeq_core::profile_api`: profile library and editor requests, JSON in and out (app process).
//! - `decodeIr`: audio file validation and decoding to raw interleaved f32 (app process).
//! - `engine*`: the real-time engine (Shizuku service or playback capture process).

pub mod engine;
pub mod ir;

use engine::{Engine, Program};
use jni::{
    JNIEnv,
    objects::{JByteBuffer, JClass, JString},
    sys::{jboolean, jdouble, jint, jlong, jstring},
};
use std::{panic::AssertUnwindSafe, path::PathBuf};

fn string(env: &mut JNIEnv, value: &JString) -> Option<String> {
    if value.is_null() {
        return None;
    }
    env.get_string(value).ok().map(Into::into)
}

fn output(env: &mut JNIEnv, value: &str) -> jstring {
    env.new_string(value)
        .map(|string| string.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_library(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    config_dir: JString,
    request: JString,
) -> jstring {
    let (Some(data_dir), Some(config_dir), Some(request)) = (
        string(&mut env, &data_dir),
        string(&mut env, &config_dir),
        string(&mut env, &request),
    ) else {
        return output(&mut env, r#"{"error":"missing argument"}"#);
    };
    let response = std::panic::catch_unwind(|| {
        massiveeq_core::profile_api::handle(&data_dir, &config_dir, &request)
    })
    .unwrap_or_else(|_| r#"{"error":"internal error"}"#.to_owned());
    output(&mut env, &response)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_sync(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    config_dir: JString,
    request: JString,
) -> jstring {
    let (Some(data_dir), Some(config_dir), Some(request)) = (
        string(&mut env, &data_dir),
        string(&mut env, &config_dir),
        string(&mut env, &request),
    ) else {
        return output(&mut env, r#"{"error":"missing argument"}"#);
    };
    let response = std::panic::catch_unwind(|| {
        massiveeq_sync::client_api::handle(&data_dir, &config_dir, "Android", &request)
    })
    .unwrap_or_else(|_| r#"{"error":"internal error"}"#.to_owned());
    output(&mut env, &response)
}

/// App process: validates and decodes an impulse response file into raw
/// interleaved float transfer format at `output_path`. Returns "" on success
/// or the error message.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_decodeIr(
    mut env: JNIEnv,
    _class: JClass,
    input_path: JString,
    output_path: JString,
) -> jstring {
    let (Some(input_path), Some(output_path)) = (
        string(&mut env, &input_path),
        string(&mut env, &output_path),
    ) else {
        return output(&mut env, "missing argument");
    };
    let message = std::panic::catch_unwind(|| {
        match ir::decode_ir_to_file(&PathBuf::from(&input_path), &PathBuf::from(&output_path)) {
            Ok(()) => String::new(),
            Err(error) => error.to_string(),
        }
    })
    .unwrap_or_else(|_| "internal error".to_owned());
    output(&mut env, &message)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineCreate(
    _env: JNIEnv,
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
    mut env: JNIEnv,
    _class: JClass,
    handle: jlong,
    text: JString,
    profile_dir: JString,
    trim_db: jdouble,
    bypassed: jboolean,
) -> jstring {
    let text = string(&mut env, &text);
    let profile_dir = string(&mut env, &profile_dir).unwrap_or_default();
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
                bypassed: bypassed != 0,
            },
        };
        match engine.load(program) {
            Ok(()) => String::new(),
            Err(error) => error.to_string(),
        }
    }))
    .unwrap_or_else(|_| "internal error".to_owned());
    output(&mut env, &message)
}

/// Audio thread: `input` holds `samples` interleaved stereo i16 values,
/// `output` receives float samples. Both are direct, native-order buffers.
/// Returns the float samples written, or -1 on error.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineProcess(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    input: JByteBuffer,
    output_buffer: JByteBuffer,
    samples: jint,
) -> jint {
    std::panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(engine) = engine_ref(handle) else {
            return -1;
        };
        let (Ok(input_ptr), Ok(input_len), Ok(output_ptr), Ok(output_len)) = (
            env.get_direct_buffer_address(&input),
            env.get_direct_buffer_capacity(&input),
            env.get_direct_buffer_address(&output_buffer),
            env.get_direct_buffer_capacity(&output_buffer),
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
    _env: JNIEnv,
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
    _env: JNIEnv,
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
