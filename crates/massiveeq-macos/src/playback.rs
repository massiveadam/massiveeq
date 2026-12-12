use massiveeq_core::{
    ProfileAnalysis, ProfileDocument, analyze_profile, analyze_profile_preview, fit_to_sample_rate,
    parse_text,
};
use massiveeq_dsp::{
    CompileOptions, ProfileProcessor, attenuate_for_comparison, compile_bypass_with_gain,
    compile_profile, hold_output_gain, perceived_output_level_db, tone::MAX_LEVEL_DB,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Source {
    text: String,
    directory: String,
    trim: f64,
}

#[derive(Deserialize)]
struct Playback {
    sources: Vec<Source>,
    active: Option<usize>,
    #[serde(default)]
    matched: bool,
}

// Preview and playback arrive on different queues. Serialize cache misses,
// sharing the exact IR gain analysis rather than approximating it in Swift.
fn compiled_source(
    document: &ProfileDocument,
    options: &CompileOptions,
) -> Result<massiveeq_dsp::CompiledProfile, String> {
    use std::sync::Mutex;
    type Entry = (
        ProfileDocument,
        std::path::PathBuf,
        Vec<String>,
        massiveeq_dsp::CompiledProfile,
    );
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let stamps = document
        .convolutions
        .iter()
        .map(|ir| {
            std::fs::metadata(options.profile_dir.join(&ir.path))
                .map(|m| format!("{m:?}"))
                .map_err(|e| e.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if (1..=65536).contains(&options.quantum)
        && let Some(i) = cache.iter().position(|(doc, dir, assets, p)| {
            doc == document
                && *dir == options.profile_dir
                && *assets == stamps
                && p.sample_rate == options.sample_rate
                && p.analysis.manual_trim_db == options.manual_trim_db
        })
    {
        let entry = cache.remove(i);
        let mut profile = entry.3.clone();
        cache.push(entry);
        profile.quantum = options.quantum;
        return Ok(profile);
    }
    let profile = compile_profile(document, options).map_err(|e| e.to_string())?;
    if cache.len() >= massiveeq_core::MAX_COMPARISON_PROFILES {
        cache.remove(0);
    }
    cache.push((
        document.clone(),
        options.profile_dir.clone(),
        stamps,
        profile.clone(),
    ));
    Ok(profile)
}

pub(crate) fn processor(
    request: &str,
    sample_rate: u32,
    quantum: u32,
    held_gain: Option<f64>,
) -> Result<(Box<ProfileProcessor>, f64), String> {
    let playback: Playback = serde_json::from_str(request).map_err(|error| error.to_string())?;
    if playback.sources.is_empty()
        || playback.sources.len() > massiveeq_core::MAX_COMPARISON_PROFILES
        || playback
            .active
            .is_some_and(|index| index >= playback.sources.len())
    {
        return Err("Invalid playback selection.".into());
    }
    let mut compiled = Vec::with_capacity(playback.sources.len());
    for source in &playback.sources {
        let mut document = parse_text("", &source.text);
        if let Some(error) = document
            .diagnostics
            .iter()
            .find(|error| error.level == massiveeq_core::DiagnosticLevel::Error)
        {
            return Err(error.message.clone());
        }
        fit_to_sample_rate(&mut document, f64::from(sample_rate));
        let mut options = CompileOptions::stereo(sample_rate, quantum, &source.directory);
        options.manual_trim_db = source.trim;
        let profile = compiled_source(&document, &options)?;
        if profile.input_channels != 2 || profile.output_channels != 2 {
            return Err("This output requires a stereo EQ profile.".into());
        }
        compiled.push(profile);
    }
    let latency = compiled[0].latency_frames;
    if compiled
        .iter()
        .any(|profile| profile.latency_frames != latency)
    {
        return Err("Comparison candidates have incompatible processing latency.".into());
    }
    let target = compiled
        .iter()
        .map(perceived_output_level_db)
        .fold(0.0_f64, f64::min);
    let mut selected = match playback.active {
        Some(index) => {
            let mut selected = compiled.swap_remove(index);
            if playback.matched {
                let attenuation = target - perceived_output_level_db(&selected);
                attenuate_for_comparison(&mut selected, attenuation)
                    .map_err(|error| error.to_string())?;
            }
            selected
        }
        None => {
            let mut dry = compile_bypass_with_gain(sample_rate, quantum, 2, target);
            dry.latency_frames = latency;
            dry
        }
    };
    if let Some(gain) = held_gain
        && playback.active.is_some()
    {
        hold_output_gain(&mut selected, gain, -1.0 - f64::from(MAX_LEVEL_DB))
            .map_err(|error| error.to_string())?;
    }
    ProfileProcessor::new(&selected)
        .map(|processor| (Box::new(processor), selected.analysis.effective_gain_db))
        .map_err(|error| error.to_string())
}

pub(crate) fn analyze(
    document: &ProfileDocument,
    directory: Option<&std::path::Path>,
    sample_rate: f64,
    trim: f64,
    preview: bool,
) -> Result<ProfileAnalysis, String> {
    let mut document = document.clone();
    document.name.clear();
    fit_to_sample_rate(&mut document, sample_rate);
    let Some(directory) = directory.filter(|_| !document.convolutions.is_empty()) else {
        return Ok(if preview {
            analyze_profile_preview(&document, sample_rate, trim)
        } else {
            analyze_profile(&document, sample_rate, trim)
        });
    };
    let mut options = CompileOptions::stereo(sample_rate.round() as u32, 512, directory);
    options.manual_trim_db = trim;
    let compiled = compiled_source(&document, &options)?;
    let summary = compiled.analysis;
    let channel = |channel: &massiveeq_dsp::ChannelResponse| massiveeq_core::ChannelAnalysis {
        preamp_db: channel.source_preamp_db,
        peak_db: channel.uncorrected_peak_db,
        response: channel
            .response
            .iter()
            .map(|point| massiveeq_core::analysis::ResponsePoint {
                frequency: point.frequency,
                gain_db: point.gain_db,
            })
            .collect(),
    };
    Ok(massiveeq_core::ProfileAnalysis {
        left: channel(&summary.channels[0]),
        right: channel(&summary.channels[1]),
        match_gain_db: summary.match_gain_db,
        manual_trim_db: summary.manual_trim_db,
        safety_attenuation_db: summary.safety_attenuation_db,
        effective_gain_db: summary.effective_gain_db,
        headroom_limited: summary.headroom_limited,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use massiveeq_core::analysis::{graphic_gain_db, response_at};

    #[test]
    fn playback_and_preview_accept_a_profile_above_the_output_limit() {
        let low = "Filter: ON PK Fc 1000 Hz Gain -6 dB Q 2\n";
        let text = format!("{low}Filter: ON HSC Fc 15799 Hz Gain 6 dB Q 0.7\n");
        let plan = |text: &str| {
            serde_json::json!({
                "sources": [{"text": text, "directory": ".", "trim": 0.0}],
                "active": 0,
            })
            .to_string()
        };
        let (_, low_gain) = processor(&plan(low), 24_000, 512, None).unwrap();
        let (_, gain) = processor(&plan(&text), 24_000, 512, None).unwrap();
        assert_eq!(gain, low_gain);

        let document = parse_text("", &text);
        let low_preview = analyze(&parse_text("", low), None, 24_000.0, 0.0, true).unwrap();
        let preview = analyze(&document, None, 24_000.0, 0.0, true).unwrap();
        assert_eq!(
            response_at(&preview.left.response, 10_000.0),
            response_at(&low_preview.left.response, 10_000.0)
        );
        let full = analyze(&document, None, 48_000.0, 0.0, true).unwrap();
        assert!(response_at(&full.left.response, 19_000.0) > 3.0);
        assert_eq!(document.filters[1].frequency, 15799.0);
    }

    #[test]
    fn graphic_eq_keeps_its_in_range_slope_when_the_rate_drops() {
        let mut document = parse_text("", "GraphicEQ: 100 0; 4000 2; 18000 8");
        let gain = graphic_gain_db(&document.graphic_eqs[0], 10_000.0);
        fit_to_sample_rate(&mut document, 24_000.0);
        let equalizer = &document.graphic_eqs[0];
        assert!(equalizer.points.last().unwrap().frequency < 12_000.0);
        assert!((gain - graphic_gain_db(equalizer, 10_000.0)).abs() < 1e-12);
        assert!(compile_profile(&document, &CompileOptions::stereo(24_000, 512, ".")).is_ok());
    }
}
