//! Fit a few filters that bring a measurement to a target below a cutoff.
//!
//! Low frequencies vary little between heads once a headphone seals, so a
//! measurement is a sound guide there; above roughly 1 kHz, the response on a
//! listener's head differs from any fixture and is better tuned by ear. This
//! fit therefore corrects only up to the cutoff and penalises any change it
//! would make above it.
#[cfg(test)]
use crate::analysis::filter_gain_db;
use crate::analysis::{Bin, filter_coefficients};
use crate::curve::{CurvePoint, alignment_level, curve_at};
use crate::{ChannelSelection, Filter, FilterKind};

/// The sample rate filters are evaluated at while fitting. The graph and audio
/// design them at the output's rate; below the cutoff the difference is tiny.
const FIT_RATE: f64 = 48_000.0;
const MAX_GAIN_DB: f64 = 12.0;
const Q_STEPS: [f64; 8] = [0.5, 0.71, 1.0, 1.4, 2.0, 2.8, 4.0, 5.6];

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Fit {
    /// The filters to add, in ascending frequency.
    pub filters: Vec<Filter>,
    /// RMS distance from the target below the cutoff before and after, in dB.
    pub rms_before_db: f64,
    pub rms_after_db: f64,
}

/// The target's centre: the line itself, or the middle of a range.
fn target_center(target: &[CurvePoint], frequency: f64) -> f64 {
    let (low, high) = curve_at(target, frequency);
    (low + high) / 2.0
}

/// What `filters` add to the corrected curve as the graph shows it. The graph
/// realigns the corrected curve over 630 Hz ± one octave, so a band that
/// moves that window moves the whole curve with it.
fn shown(filters: &[Filter]) -> impl Fn(f64) -> f64 + '_ {
    let coefficients: Vec<_> = filters
        .iter()
        .map(|f| filter_coefficients(f, FIT_RATE))
        .collect();
    let raw = move |f: f64| {
        let bin = Bin::new(f, FIT_RATE);
        coefficients
            .iter()
            .map(|&(b, a)| bin.gain(b, a))
            .sum::<f64>()
    };
    let shift = alignment_level(&raw);
    move |f| raw(f) - shift
}

struct Problem {
    /// Log-spaced frequencies below the cutoff, and the error to fix at each:
    /// target − (measurement + existing EQ), aligned as the graph aligns them.
    below: Vec<(f64, f64)>,
    /// Frequencies above the cutoff, where the fit should change nothing.
    above: Vec<f64>,
}

impl Problem {
    fn new(
        measurement: &[CurvePoint],
        target: &[CurvePoint],
        existing: &dyn Fn(f64) -> f64,
        cutoff: f64,
    ) -> Self {
        let corrected = |f: f64| curve_at(measurement, f).0 + existing(f);
        // Align both curves as the graph does, so the fit matches what is shown.
        let offset = alignment_level(&|f| target_center(target, f)) - alignment_level(&corrected);
        let octaves = (cutoff / 20.0).log2();
        let count = (octaves * 24.0).ceil().max(2.0) as usize;
        let below = (0..=count)
            .map(|i| {
                let f = 20.0 * 2.0_f64.powf(octaves * i as f64 / count as f64);
                (f, target_center(target, f) - corrected(f) - offset)
            })
            .collect();
        let top = (20_000.0 / cutoff).log2();
        let above = (1..=(top * 6.0).ceil() as usize)
            .map(|i| cutoff * 2.0_f64.powf(top * i as f64 / (top * 6.0).ceil()))
            .collect();
        Self { below, above }
    }

    /// Squared error left after `filters`, plus any change made above the cutoff.
    fn cost(&self, filters: &[Filter]) -> f64 {
        let response = shown(filters);
        let below = self
            .below
            .iter()
            .map(|(f, error)| (error - response(*f)).powi(2))
            .sum::<f64>()
            / self.below.len() as f64;
        let above = self.above.iter().map(|f| response(*f).powi(2)).sum::<f64>()
            / self.above.len().max(1) as f64;
        below + 2.0 * above
    }

    fn rms(&self, filters: &[Filter]) -> f64 {
        let response = shown(filters);
        (self
            .below
            .iter()
            .map(|(f, error)| (error - response(*f)).powi(2))
            .sum::<f64>()
            / self.below.len() as f64)
            .sqrt()
    }
}

fn band(kind: FilterKind, frequency: f64, gain_db: f64, q: f64) -> Filter {
    Filter {
        enabled: true,
        kind,
        frequency,
        gain_db: gain_db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB),
        q,
        bandwidth: None,
        channels: ChannelSelection::All,
    }
}

/// The gain that best fits one filter shape: filters scale close to linearly
/// in dB with their gain, so project the error onto a unit response.
fn best_gain(problem: &Problem, fixed: &[f64], mut candidate: Filter) -> Filter {
    candidate.gain_db = 1.0;

    let unit_band = [candidate.clone()];
    let unit_response = shown(&unit_band);
    let (mut dot, mut norm) = (0.0, 0.0);
    for ((f, error), base) in problem.below.iter().zip(fixed) {
        let unit = unit_response(*f);
        dot += (error - base) * unit;
        norm += unit * unit;
    }
    // Changes above the cutoff count against the fit, as in `cost`.
    let weight = 2.0 * problem.below.len() as f64 / problem.above.len().max(1) as f64;
    for f in &problem.above {
        let unit = unit_response(*f);
        norm += weight * unit * unit;
    }
    candidate.gain_db = if norm > 0.0 {
        (dot / norm).clamp(-MAX_GAIN_DB, MAX_GAIN_DB)
    } else {
        0.0
    };
    candidate
}

/// Fit up to `max_bands` filters (a low shelf and peaks) that bring
/// `measurement` with the `existing` EQ to `target` below `cutoff` Hz. A range
/// is fitted to its centre. Returns no filters when it is already within a
/// quarter decibel.
pub fn fit_below(
    measurement: &[CurvePoint],
    target: &[CurvePoint],
    existing: &dyn Fn(f64) -> f64,
    cutoff: f64,
    max_bands: usize,
) -> Fit {
    let cutoff = cutoff.clamp(100.0, 5_000.0);
    let problem = Problem::new(measurement, target, existing, cutoff);
    let rms_before_db = problem.rms(&[]);
    let mut filters: Vec<Filter> = Vec::new();
    let mut cost = problem.cost(&filters);
    for _ in 0..max_bands {
        if problem.rms(&filters) < 0.25 {
            break;
        }
        // Try every shape on a grid, each at its best gain.
        let mut best: Option<(f64, Filter)> = None;
        let fixed: Vec<_> = {
            let response = shown(&filters);
            problem.below.iter().map(|(f, _)| response(*f)).collect()
        };
        let steps = ((cutoff / 20.0).log2() * 6.0).ceil() as usize;
        for i in 0..=steps {
            let frequency = 20.0 * (cutoff / 20.0).powf(i as f64 / steps as f64);
            let mut shapes = vec![(FilterKind::LowShelf, 0.71)];
            if frequency >= 25.0 {
                shapes.extend(Q_STEPS.iter().map(|q| (FilterKind::Peaking, *q)));
            }
            for (kind, q) in shapes {
                let candidate = best_gain(&problem, &fixed, band(kind, frequency, 0.0, q));
                if candidate.gain_db.abs() < 0.2 {
                    continue;
                }
                let mut trial = filters.clone();
                trial.push(candidate.clone());
                let trial_cost = problem.cost(&trial);
                if best.as_ref().is_none_or(|(c, _)| trial_cost < *c) {
                    best = Some((trial_cost, candidate));
                }
            }
        }
        let Some((new_cost, candidate)) = best else {
            break;
        };
        // Stop once another band stops paying for itself.
        if new_cost > cost * 0.85 {
            break;
        }
        filters.push(candidate);
        cost = refine(&problem, &mut filters);
    }
    for filter in &mut filters {
        filter.frequency = (filter.frequency * 10.0).round() / 10.0;
        filter.gain_db = (filter.gain_db * 10.0).round() / 10.0;
        filter.q = (filter.q * 100.0).round() / 100.0;
    }
    filters.retain(|filter| filter.gain_db.abs() >= 0.2);
    filters.sort_by(|a, b| a.frequency.total_cmp(&b.frequency));
    Fit {
        rms_after_db: problem.rms(&filters),
        rms_before_db,
        filters,
    }
}

/// Nudge every band's frequency, Q, and gain while that lowers the cost.
fn refine(problem: &Problem, filters: &mut [Filter]) -> f64 {
    let mut cost = problem.cost(filters);
    let mut step = 1.0;
    for _ in 0..24 {
        let mut improved = false;
        for index in 0..filters.len() {
            let original = filters[index].clone();
            let moves = [
                (2.0_f64.powf(step / 12.0), 1.0, 0.0),
                (2.0_f64.powf(-step / 12.0), 1.0, 0.0),
                (1.0, 1.0 + 0.15 * step, 0.0),
                (1.0, 1.0 / (1.0 + 0.15 * step), 0.0),
                (1.0, 1.0, 0.25 * step),
                (1.0, 1.0, -0.25 * step),
            ];
            for (f_scale, q_scale, gain_step) in moves {
                let mut trial = original.clone();
                trial.frequency = (trial.frequency * f_scale).clamp(20.0, 20_000.0);
                if trial.kind == FilterKind::Peaking {
                    trial.q = (trial.q * q_scale).clamp(0.3, 8.0);
                }
                trial.gain_db = (trial.gain_db + gain_step).clamp(-MAX_GAIN_DB, MAX_GAIN_DB);
                let saved = std::mem::replace(&mut filters[index], trial);
                let trial_cost = problem.cost(filters);
                if trial_cost < cost - 1e-9 {
                    cost = trial_cost;
                    improved = true;
                    break;
                }
                filters[index] = saved;
            }
        }
        if !improved {
            step /= 2.0;
            if step < 0.1 {
                break;
            }
        }
    }
    cost
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(f: impl Fn(f64) -> f64) -> Vec<CurvePoint> {
        (0..300)
            .map(|i| {
                let frequency = 20.0 * 1000.0_f64.powf(i as f64 / 299.0);
                let value = f(frequency);
                CurvePoint {
                    frequency,
                    low: value,
                    high: value,
                }
            })
            .collect()
    }

    fn response(filters: &[Filter], f: f64) -> f64 {
        filters
            .iter()
            .map(|filter| filter_gain_db(filter, f, FIT_RATE))
            .sum()
    }

    #[test]
    fn corrects_a_bass_shortfall_and_leaves_the_treble() {
        // A headphone 6 dB light in the bass against a flat target, with a
        // treble peak the fit must not touch.
        let shortfall = band(FilterKind::LowShelf, 120.0, -6.0, 0.71);
        let peak = band(FilterKind::Peaking, 6_000.0, 8.0, 3.0);
        let measurement = curve(|f| response(&[shortfall.clone(), peak.clone()], f));
        let target = curve(|_| 0.0);
        let fit = fit_below(&measurement, &target, &|_| 0.0, 1_000.0, 4);
        assert!(!fit.filters.is_empty());
        assert!(fit.rms_before_db > 2.0, "{fit:?}");
        assert!(fit.rms_after_db < 0.5, "{fit:?}");
        for f in [30.0, 60.0, 120.0, 300.0] {
            let corrected = curve_at(&measurement, f).0 + response(&fit.filters, f);
            assert!(corrected.abs() < 1.0, "{f} Hz: {corrected}");
        }
        // Above the cutoff the EQ stays close to flat.
        for f in [3_000.0, 6_000.0, 12_000.0] {
            assert!(response(&fit.filters, f).abs() < 0.6, "{f} Hz");
        }
        assert!(fit.filters.len() <= 4);
    }

    #[test]
    fn reports_the_error_the_graph_shows_after_realignment() {
        // A broad peak inside the 630 Hz alignment window: correcting it
        // moves the window's level, and the graph realigns the curve.
        let peak = band(FilterKind::Peaking, 350.0, 10.0, 0.7);
        let measurement = curve(|f| response(std::slice::from_ref(&peak), f));
        let target = curve(|_| 0.0);
        let fit = fit_below(&measurement, &target, &|_| 0.0, 1_000.0, 4);
        let corrected = |f: f64| curve_at(&measurement, f).0 + response(&fit.filters, f);
        let shift = alignment_level(&corrected);
        let octaves = (1_000.0_f64 / 20.0).log2();
        let count = (octaves * 24.0).ceil() as usize;
        let shown = ((0..=count)
            .map(|i| {
                let f = 20.0 * 2.0_f64.powf(octaves * i as f64 / count as f64);
                (corrected(f) - shift).powi(2)
            })
            .sum::<f64>()
            / (count + 1) as f64)
            .sqrt();
        assert!(
            (shown - fit.rms_after_db).abs() < 0.05,
            "{shown} vs {fit:?}"
        );
    }

    #[test]
    fn fits_the_middle_of_a_range_and_respects_existing_eq() {
        let measurement = curve(|f| -4.0 * (-(f / 80.0).log2().powi(2)).exp());
        let target: Vec<_> = curve(|_| 0.0)
            .into_iter()
            .map(|p| CurvePoint {
                low: p.low - 2.0,
                high: p.high + 2.0,
                ..p
            })
            .collect();
        // The bass dip is already fixed by existing EQ: nothing to add.
        let measured = curve_at(&measurement, 80.0).0;
        assert!(measured < -3.5);
        let existing = |f: f64| -curve_at(&measurement, f).0;
        let fit = fit_below(&measurement, &target, &existing, 1_000.0, 4);
        assert!(fit.filters.is_empty(), "{fit:?}");
        // Without it, the fit adds a boost near 80 Hz.
        let fit = fit_below(&measurement, &target, &|_| 0.0, 1_000.0, 4);
        assert!(response(&fit.filters, 80.0) > 3.0, "{fit:?}");
    }
}
