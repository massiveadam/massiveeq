//! Measurement and target previews shared by native profile editors.
use crate::{
    Channel, CurvePoint, Curves, MAX_FILTERS_PER_CHANNEL, ProfileAnalysis, ProfileDocument,
    alignment_level,
    analysis::response_at,
    curve_at,
    fit::{Fit, fit_below},
    is_range, measurement_field, preference,
};
use serde::Serialize;

const BASS_CUTOFF: f64 = 1000.0;
const MAX_FIT_BANDS: usize = 4;

#[derive(Serialize)]
pub struct CurveOverview {
    pub measurement: bool,
    pub target: bool,
    pub target_range: bool,
    pub per_ear: bool,
    pub uses_takes: bool,
    pub placements: usize,
    pub measurement_name: Option<String>,
    pub target_name: Option<String>,
    pub context: String,
    pub bass_db: f64,
    pub treble_db: f64,
}

impl From<&Curves> for CurveOverview {
    fn from(curves: &Curves) -> Self {
        let name = |metadata: &Option<crate::CurveMetadata>| {
            metadata
                .as_ref()
                .map(|metadata| metadata.source.trim())
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        };
        Self {
            measurement: curves.measurement.is_some(),
            target: curves.target.is_some(),
            target_range: curves.target.as_deref().is_some_and(is_range),
            per_ear: curves.measurement_channels.is_some(),
            uses_takes: curves.measurement_set.is_some(),
            placements: curves.placements.len(),
            measurement_name: name(&curves.measurement_metadata),
            target_name: name(&curves.target_metadata),
            context: curves.context_note(),
            bass_db: curves.target_adjustment.bass_db,
            treble_db: curves.target_adjustment.treble_db,
        }
    }
}

#[derive(Serialize)]
pub struct CurveOverlay {
    pub target: Vec<CurvePoint>,
    pub measurement_left: Vec<CurvePoint>,
    pub measurement_right: Vec<CurvePoint>,
    pub corrected_left: Vec<CurvePoint>,
    pub corrected_right: Vec<CurvePoint>,
    pub placement_outer: Vec<CurvePoint>,
    pub placement_inner: Vec<CurvePoint>,
}

fn placement_field(curves: &Curves) -> Option<crate::MeasurementField> {
    let measurement = curves.measurement.as_deref()?;
    if curves.placements.is_empty() {
        return None;
    }
    let takes = std::iter::once(measurement)
        .chain(curves.placements.iter().map(Vec::as_slice))
        .collect::<Vec<_>>();
    measurement_field(&takes)
}

fn visual_trace(values: impl Fn(f64) -> (f64, f64), offset: f64) -> Vec<CurvePoint> {
    const STEPS: usize = 400;
    (0..STEPS)
        .map(|index| {
            let frequency = 20.0 * 1000.0_f64.powf(index as f64 / (STEPS - 1) as f64);
            let (low, high) = values(frequency);
            CurvePoint {
                frequency,
                low: low - offset,
                high: high - offset,
            }
        })
        .collect()
}

fn line(values: impl Fn(f64) -> f64, offset: f64) -> Vec<CurvePoint> {
    visual_trace(
        |frequency| {
            let gain = values(frequency);
            (gain, gain)
        },
        offset,
    )
}

pub fn curve_overlay(curves: &Curves, analysis: &ProfileAnalysis) -> CurveOverlay {
    let target = curves.target.as_deref().map_or_else(Vec::new, |points| {
        let points = preference::adjusted(points, curves.target_adjustment);
        let offset = alignment_level(&|f| {
            let (low, high) = curve_at(&points, f);
            (low + high) / 2.0
        });
        visual_trace(|f| curve_at(&points, f), offset)
    });
    let mut result = CurveOverlay {
        target,
        measurement_left: Vec::new(),
        measurement_right: Vec::new(),
        corrected_left: Vec::new(),
        corrected_right: Vec::new(),
        placement_outer: Vec::new(),
        placement_inner: Vec::new(),
    };
    let Some(measurement) = curves.measurement.as_deref() else {
        return result;
    };
    let field = placement_field(curves);
    let typical = field.as_ref().map_or(measurement, |field| &field.median);
    let channels = curves.measurement_channels.as_ref();
    let raw_left = |f| curve_at(channels.map_or(typical, |set| &set.left), f).0;
    let raw_right = |f| curve_at(channels.map_or(typical, |set| &set.right), f).0;
    let raw_offset = alignment_level(&|f| (raw_left(f) + raw_right(f)) / 2.0);
    result.measurement_left = line(raw_left, raw_offset);
    if let Some(field) = &field {
        result.placement_outer = visual_trace(|f| curve_at(&field.outer, f), raw_offset);
        result.placement_inner = visual_trace(|f| curve_at(&field.inner, f), raw_offset);
    }
    let left = |f| raw_left(f) + response_at(&analysis.left.response, f);
    let right = |f| raw_right(f) + response_at(&analysis.right.response, f);
    if channels.is_some() {
        let offset = alignment_level(&|f| (left(f) + right(f)) / 2.0);
        result.measurement_right = line(raw_right, raw_offset);
        result.corrected_left = line(left, offset);
        result.corrected_right = line(right, offset);
    } else {
        result.corrected_left = line(left, alignment_level(&left));
        if !analysis
            .left
            .response
            .iter()
            .zip(&analysis.right.response)
            .all(|(left, right)| (left.gain_db - right.gain_db).abs() < 0.01)
        {
            result.corrected_right = line(right, alignment_level(&right));
        }
    }
    result
}

pub fn fit_profile_bass(
    curves: &Curves,
    document: &ProfileDocument,
    analysis: &ProfileAnalysis,
) -> Result<Fit, String> {
    let Some((measurement, target)) = curves.measurement.as_deref().zip(curves.target.as_deref())
    else {
        return Err("Load a measurement and a target before fitting bass.".into());
    };
    let field = placement_field(curves);
    let measurement = field.as_ref().map_or(measurement, |field| &field.median);
    let target = preference::adjusted(target, curves.target_adjustment);
    let existing = |f: f64| {
        (response_at(&analysis.left.response, f) + response_at(&analysis.right.response, f)) / 2.0
    };
    let occupied = [Channel::Left, Channel::Right]
        .into_iter()
        .map(|ear| document.filters_for(ear).count())
        .max()
        .unwrap_or(0);
    let available = MAX_FILTERS_PER_CHANNEL.saturating_sub(occupied);
    let fit = fit_below(measurement, &target, &existing, BASS_CUTOFF, MAX_FIT_BANDS);
    if fit.filters.len() > available {
        return Err(format!(
            "The fit requires {} more bands. Remove some bands and try again.",
            fit.filters.len() - available
        ));
    }
    Ok(fit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MeasurementChannels, analyze_profile_preview, parse_text};

    fn points(gain: impl Fn(f64) -> f64) -> Vec<CurvePoint> {
        visual_trace(|frequency| (gain(frequency), gain(frequency)), 0.0)
    }

    #[test]
    fn preview_preserves_level_difference_between_measured_ears() {
        let curves = Curves {
            measurement: Some(points(|_| 80.0)),
            measurement_channels: Some(MeasurementChannels {
                left: points(|_| 83.0),
                right: points(|_| 77.0),
            }),
            ..Curves::default()
        };
        let analysis = analyze_profile_preview(&parse_text("", ""), 48_000.0, 0.0);
        let preview = curve_overlay(&curves, &analysis);
        assert!((preview.corrected_left[100].low - 3.0).abs() < 0.01);
        assert!((preview.corrected_right[100].low + 3.0).abs() < 0.01);
    }

    #[test]
    fn fit_uses_the_adjusted_target_and_keeps_the_existing_profile_intact() {
        let document = parse_text("Headphones", "Filter 1: ON PK Fc 5000 Hz Gain -4 dB Q 3");
        let analysis = analyze_profile_preview(&document, 48_000.0, 0.0);
        let reference = points(|f| response_at(&analysis.left.response, f));
        let curves = Curves {
            measurement: Some(points(|_| 80.0)),
            target: Some(reference),
            target_adjustment: crate::TargetAdjustment {
                bass_db: 7.0,
                treble_db: 0.0,
            },
            ..Curves::default()
        };
        let fit = fit_profile_bass(&curves, &document, &analysis).unwrap();
        assert!(!fit.filters.is_empty());
        assert!(fit.rms_after_db < fit.rms_before_db * 0.5);
        assert_eq!(document.filters.len(), 1);
    }
}
