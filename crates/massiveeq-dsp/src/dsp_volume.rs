use massiveeq_core::{level_gain, volume_level};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Most channels a MassiveEQ sink takes in (7.1).
pub const MAX_CHANNELS: usize = 8;

/// Below this PipeWire volume (about -140 dB) a channel counts as silent.
const SILENT: f32 = 1e-7;

/// The volume of a MassiveEQ sink that is the system output, on MassiveEQ's
/// even decibel scale. PipeWire still applies the sink's own (cubic) volume
/// to the samples it hands over; the DSP multiplies by the ratio between the
/// two, so the result follows the decibel scale exactly. The sink's PipeWire
/// thread writes this; the real-time thread only reads it.
pub struct DspVolume {
    channels: usize,
    /// Per sink channel, the user's volume level (0 to 1, as desktops show
    /// it) and the linear volume PipeWire applies, as one pair of f32 bits.
    /// One atomic keeps the real-time thread from pairing a new volume with
    /// an old level, which for one cycle could boost by tens of decibels.
    volumes: [AtomicU64; MAX_CHANNELS],
    muted: AtomicBool,
    /// PipeWire reports a new sink at 100% before the saved level is put
    /// back. The level follows reports only once the service restored it.
    armed: AtomicBool,
}

impl DspVolume {
    pub fn new(channels: usize, level: f64) -> Self {
        Self {
            channels: channels.clamp(1, MAX_CHANNELS),
            volumes: std::array::from_fn(|_| AtomicU64::new(pack(level as f32, 1.0))),
            muted: AtomicBool::new(false),
            armed: AtomicBool::new(false),
        }
    }

    pub fn arm(&self) {
        self.armed.store(true, Ordering::Release);
    }

    /// Linear PipeWire channel volumes, as the sink reports them. Called from
    /// one thread only.
    pub fn set_channel_volumes(&self, volumes: &[f32]) {
        if volumes.is_empty() {
            return;
        }
        let armed = self.armed.load(Ordering::Acquire);
        for channel in 0..self.channels {
            let volume = volumes[channel.min(volumes.len() - 1)].max(0.0);
            // Only the sink's PipeWire thread writes, so the level read here
            // is still current when the pair is stored.
            let slot = &self.volumes[channel];
            let level = if armed {
                volume_level(volume as f64) as f32
            } else {
                unpack(slot.load(Ordering::Relaxed)).0
            };
            slot.store(pack(level, volume), Ordering::Relaxed);
        }
    }

    pub fn armed(&self) -> bool {
        self.armed.load(Ordering::Acquire)
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }

    /// The loudest channel's level, which is what desktops show.
    pub fn level(&self) -> f64 {
        self.volumes
            .iter()
            .take(self.channels)
            .map(|volume| unpack(volume.load(Ordering::Relaxed)).0 as f64)
            .fold(0.0, f64::max)
    }

    /// The gain the DSP applies to one sink channel, on top of PipeWire's.
    #[inline]
    pub fn gain(&self, channel: usize) -> f32 {
        let (net, scale) = self.gains(channel);
        net / scale
    }

    pub fn muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub(crate) fn gains(&self, channel: usize) -> (f32, f32) {
        let (level, applied) =
            unpack(self.volumes[channel.min(self.channels - 1)].load(Ordering::Relaxed));
        if self.muted() || !applied.is_finite() || applied < SILENT {
            return (0., 1.);
        }
        (level_gain(level as f64) as f32, applied)
    }

    /// The total gain from the sink's input to the speakers for a channel.
    #[cfg(test)]
    fn net_gain(&self, channel: usize) -> f32 {
        self.gain(channel) * unpack(self.volumes[channel].load(Ordering::Relaxed)).1
    }
}

/// A level and an applied volume as one atomic value.
fn pack(level: f32, applied: f32) -> u64 {
    (u64::from(level.to_bits()) << 32) | u64::from(applied.to_bits())
}

fn unpack(bits: u64) -> (f32, f32) {
    (
        f32::from_bits((bits >> 32) as u32),
        f32::from_bits(bits as u32),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn db(gain: f32) -> f32 {
        20.0 * gain.log10()
    }

    #[test]
    fn the_saved_level_holds_while_the_new_sink_reports_100_percent() {
        let volume = DspVolume::new(2, 0.5);
        volume.set_channel_volumes(&[1.0, 1.0]);
        assert!((db(volume.net_gain(0)) + 25.0).abs() < 1e-3);
        // The service shows the saved level on the sink: still -25 dB.
        volume.set_channel_volumes(&[0.125, 0.125]);
        assert!((db(volume.net_gain(0)) + 25.0).abs() < 1e-3);
        assert!((volume.level() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn once_armed_the_desktop_level_maps_to_half_a_decibel_per_percent() {
        let volume = DspVolume::new(2, 1.0);
        volume.arm();
        // 0.512 is 0.8 on the desktop scale: -10 dB, though PipeWire's own
        // cubic curve would make it -5.8 dB.
        volume.set_channel_volumes(&[0.512, 0.125]);
        assert!((volume.level() - 0.8).abs() < 1e-6);
        assert!((db(volume.net_gain(0)) + 10.0).abs() < 1e-3);
        assert!((db(volume.net_gain(1)) + 25.0).abs() < 1e-3);
        volume.set_muted(true);
        assert_eq!(volume.gain(0), 0.0);
        volume.set_muted(false);
        volume.set_channel_volumes(&[0.0, 0.0]);
        assert_eq!(volume.gain(0), 0.0);
    }

    #[test]
    fn a_volume_drop_never_pairs_the_new_volume_with_the_old_level() {
        let volume = Arc::new(DspVolume::new(1, 1.0));
        volume.arm();
        let writer = {
            let volume = volume.clone();
            std::thread::spawn(move || {
                for _ in 0..20_000 {
                    volume.set_channel_volumes(&[1.0]);
                    volume.set_channel_volumes(&[1e-4]);
                }
            })
        };
        // Whatever the timing, the gain comes from one consistent level and
        // volume: 1 at full volume, about 41 at 1e-4. A torn pair (the old
        // full level over the new 1e-4 volume) would be 10,000, or +80 dB.
        while !writer.is_finished() {
            assert!(volume.gain(0) < 100.0);
        }
        writer.join().unwrap();
    }

    #[test]
    fn a_single_reported_volume_covers_every_channel() {
        let volume = DspVolume::new(8, 1.0);
        volume.arm();
        volume.set_channel_volumes(&[0.125]);
        assert!((0..8).all(|channel| volume.gain(channel) == volume.gain(0)));
    }
}
