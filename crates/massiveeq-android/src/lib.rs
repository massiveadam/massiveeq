//! JNI bridge for the MassiveEQ Android app (`io.github.massiveadam.massiveeq.Native`).
//!
//! - `massiveeq_core::profile_api`: profile library and editor requests, JSON in and out (app process).
//! - `engine*`: the real-time engine (Shizuku service process).

pub mod engine;

use engine::{Engine, Program};
use jni::{
    JNIEnv,
    objects::{JByteBuffer, JClass, JString},
    sys::{jboolean, jdouble, jint, jlong, jstring},
};
use std::path::PathBuf;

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

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineCreate(
    _env: JNIEnv,
    _class: JClass,
    sample_rate: jint,
    quantum: jint,
) -> jlong {
    match Engine::new(sample_rate.max(0) as u32, quantum.max(0) as u32) {
        Ok(engine) => Box::into_raw(Box::new(engine)) as jlong,
        Err(_) => 0,
    }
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
    let Some(engine) = engine_ref(handle) else {
        return output(&mut env, "engine not created");
    };
    let text = string(&mut env, &text);
    let profile_dir = string(&mut env, &profile_dir).unwrap_or_default();
    let program = match &text {
        None => Program::Off,
        Some(text) => Program::Profile {
            text,
            profile_dir: PathBuf::from(profile_dir),
            trim_db,
            bypassed: bypassed != 0,
        },
    };
    let message = match engine.load(program) {
        Ok(()) => String::new(),
        Err(error) => error.to_string(),
    };
    output(&mut env, &message)
}

/// Audio thread: `input` holds `samples` interleaved stereo i16 values,
/// `output` receives float samples. Both are direct, native-order buffers.
/// Returns the float samples written, or -1 on a bad buffer.
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineProcess(
    env: JNIEnv,
    _class: JClass,
    handle: jlong,
    input: JByteBuffer,
    output_buffer: JByteBuffer,
    samples: jint,
) -> jint {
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
    let output = unsafe { std::slice::from_raw_parts_mut(output_ptr as *mut f32, output_len / 4) };
    // SAFETY: the service calls this only from its single pump thread.
    unsafe { engine.process(input, output) as jint }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineLatency(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) -> jint {
    engine_ref(handle).map_or(0, |engine| engine.latency_frames() as jint)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_massiveadam_massiveeq_Native_engineDestroy(
    _env: JNIEnv,
    _class: JClass,
    handle: jlong,
) {
    if handle != 0 {
        // SAFETY: the handle came from engineCreate and the service destroys
        // it once, after its pump thread has stopped.
        drop(unsafe { Box::from_raw(handle as *mut Engine) });
    }
}

fn engine_ref<'a>(handle: jlong) -> Option<&'a Engine> {
    // SAFETY: handles come from engineCreate and stay valid until engineDestroy.
    (handle != 0).then(|| unsafe { &*(handle as *const Engine) })
}
