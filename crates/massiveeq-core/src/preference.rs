//! Bass and treble adjustments to a target, as listeners made them in
//! Harman's preference studies, and how far those preferences spread.
//!
//! - Shape: second-order shelves at 105 Hz and 2.5 kHz (Olive, Welti &
//!   McMullin 2013, AES 135 paper 8994, section 2.7). The paper gives no Q;
//!   bass 0.74 and treble 0.36 are fitted to its Fig. 7.
//! - Spread: the central 90% of 249 listeners' preferred settings, bass +0.8
//!   to +12.6 dB around a mean of +6.44, treble -6.5 to +3.2 dB around -1.41
//!   (Olive & Welti 2015, AES 139 paper 9382, as reported by Olive in 2026;
//!   means from Olive's 2017 slides). Each control has its own 90%; together
//!   they are not a joint 90% of listeners.
//!
//! The spread is given relative to the mean, which a target built on Harman's
//! average preference already includes. Around any other target it says how
//! much tastes differ, not where the most preferred setting is.
use crate::curve::{CurvePoint, TargetAdjustment};

pub const BASS_HZ: f64 = 105.0;
pub const BASS_Q: f64 = 0.74;
pub const TREBLE_HZ: f64 = 2500.0;
pub const TREBLE_Q: f64 = 0.36;
const MEAN_BASS_DB: f64 = 6.44;
const MEAN_TREBLE_DB: f64 = -1.41;
const BASS_90: (f64, f64) = (0.8, 12.6);
const TREBLE_90: (f64, f64) = (-6.5, 3.2);

/// Where the central 90% of listeners set the bass shelf, relative to the
/// average listener: about -5.6 to +6.2 dB.
pub const BASS_SPREAD_DB: (f64, f64) = (BASS_90.0 - MEAN_BASS_DB, BASS_90.1 - MEAN_BASS_DB);
/// The same for the treble shelf: about -5.1 to +4.6 dB.
pub const TREBLE_SPREAD_DB: (f64, f64) =
    (TREBLE_90.0 - MEAN_TREBLE_DB, TREBLE_90.1 - MEAN_TREBLE_DB);

/// The furthest either adjustment goes, a little past the listener spread.
pub const ADJUSTMENT_LIMIT_DB: f64 = 12.0;

/// An analog second-order (RBJ) shelf of `gain_db` at `f`, in dB.
pub fn shelf_db(f: f64, f0: f64, gain_db: f64, q: f64, low: bool) -> f64 {
    if gain_db == 0.0 {
        return 0.0;
    }
    let a = 10f64.powf(gain_db / 40.0);
    let w = f / f0;
    let (re_s2, im_s) = (-w * w, w);
    let k = a.sqrt() / q;
    // Numerator and denominator as (real, imaginary) parts, s = j w.
    let (num, den) = if low {
        ((a * (re_s2 + a), a * k * im_s), (a * re_s2 + 1.0, k * im_s))
    } else {
        ((a * (a * re_s2 + 1.0), a * k * im_s), (re_s2 + a, k * im_s))
    };
    let magnitude = num.0.hypot(num.1) / den.0.hypot(den.1);
    20.0 * magnitude.log10()
}

/// The adjustment's change at `f`, in dB.
pub fn adjustment_db(adjustment: TargetAdjustment, f: f64) -> f64 {
    shelf_db(f, BASS_HZ, adjustment.bass_db, BASS_Q, true)
        + shelf_db(f, TREBLE_HZ, adjustment.treble_db, TREBLE_Q, false)
}

/// `target` with the adjustment applied; a range moves as a whole.
pub fn adjusted(target: &[CurvePoint], adjustment: TargetAdjustment) -> Vec<CurvePoint> {
    if adjustment.is_neutral() {
        return target.to_vec();
    }
    target
        .iter()
        .map(|point| {
            let change = adjustment_db(adjustment, point.frequency);
            CurvePoint {
                frequency: point.frequency,
                low: point.low + change,
                high: point.high + change,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelves_reach_their_gain_and_leave_the_other_end_alone() {
        let bass = TargetAdjustment {
            bass_db: 6.0,
            treble_db: 0.0,
        };
        assert!((adjustment_db(bass, 20.0) - 6.0).abs() < 0.2);
        assert!((adjustment_db(bass, 105.0) - 3.0).abs() < 0.05);
        assert!(adjustment_db(bass, 2000.0).abs() < 0.2);
        let treble = TargetAdjustment {
            bass_db: 0.0,
            treble_db: -4.0,
        };
        assert!((adjustment_db(treble, 2500.0) + 2.0).abs() < 0.05);
        assert!((adjustment_db(treble, 20_000.0) + 4.0).abs() < 0.3);
        assert!(adjustment_db(treble, 100.0).abs() < 0.1);
    }

    #[test]
    fn spread_matches_the_published_ranges() {
        assert!((BASS_SPREAD_DB.0 + 5.64).abs() < 1e-9 && (BASS_SPREAD_DB.1 - 6.16).abs() < 1e-9);
        assert!(
            (TREBLE_SPREAD_DB.0 + 5.09).abs() < 1e-9 && (TREBLE_SPREAD_DB.1 - 4.61).abs() < 1e-9
        );
    }

    #[test]
    fn a_range_target_moves_as_a_whole() {
        let target = [CurvePoint {
            frequency: 50.0,
            low: -1.0,
            high: 2.0,
        }];
        let moved = adjusted(
            &target,
            TargetAdjustment {
                bass_db: 4.0,
                treble_db: 0.0,
            },
        );
        assert!((moved[0].high - moved[0].low - 3.0).abs() < 1e-9);
        assert!(moved[0].low > 2.5);
    }
}
