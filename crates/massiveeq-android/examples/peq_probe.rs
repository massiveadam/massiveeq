//! Capture stereo impulse responses through the shared DSP and Android PCM engine.

use massiveeq_android::engine::{Engine, Program};
use massiveeq_core::parse_text;
use massiveeq_dsp::{CompileOptions, ProfileProcessor, compile_profile};
use std::{
    env, fs,
    io::{BufWriter, Write},
    path::PathBuf,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [rate, block, frames, profile, output] = args.as_slice() else {
        return Err("usage: peq_probe RATE BLOCK FRAMES PROFILE OUTPUT_DIRECTORY".into());
    };
    let (rate, block, frames): (u32, u32, usize) = (rate.parse()?, block.parse()?, frames.parse()?);
    let profile = PathBuf::from(profile);
    let output = PathBuf::from(output);
    let profile_dir = profile.parent().ok_or("profile needs a parent directory")?;
    let text = fs::read_to_string(&profile)?;
    let compiled = compile_profile(
        &parse_text("PEQ probe", &text),
        &CompileOptions::stereo(rate, block, profile_dir),
    )?;
    let mut shared = ProfileProcessor::new(&compiled)?;
    let android = Engine::new(rate, block)?;
    android.load(Program::Profile {
        text: &text,
        profile_dir: profile_dir.to_owned(),
        trim_db: 0.0,
        bypassed: false,
    })?;

    let block = block as usize;
    let mut pcm = vec![0i16; block * 2];
    let mut float = vec![0.0f32; block * 2];
    let mut left = vec![0.0f32; block];
    let mut right = vec![0.0f32; block];
    let mut shared_output = [vec![0.0f32; block], vec![0.0f32; block]];
    // The Android engine crossfades from bypass on load. Let that finish before
    // starting the impulse response, with both filter states still at zero.
    for _ in 0..(rate as usize / 20).div_ceil(block) {
        assert_eq!(unsafe { android.process(&pcm, &mut float) }, block * 2);
    }

    let mut shared_file = BufWriter::new(fs::File::create(output.join("shared.f32"))?);
    let mut android_file = BufWriter::new(fs::File::create(output.join("android.f32"))?);
    pcm[..2].copy_from_slice(&[8192, -8192]);
    left[0] = 0.25;
    right[0] = -0.25;
    for start in (0..frames).step_by(block) {
        let count = block.min(frames - start);
        shared.process(&[&left, &right], &mut shared_output, count)?;
        assert_eq!(
            unsafe { android.process(&pcm[..count * 2], &mut float) },
            count * 2
        );
        for i in 0..count {
            for (channel, plane) in shared_output.iter().enumerate() {
                shared_file.write_all(&plane[i].to_le_bytes())?;
                android_file.write_all(&float[2 * i + channel].to_le_bytes())?;
            }
        }
        pcm[..2].fill(0);
        left[0] = 0.0;
        right[0] = 0.0;
    }
    shared_file.flush()?;
    android_file.flush()?;
    println!("{}", serde_json::to_string(&compiled.analysis)?);
    Ok(())
}
