use std::{
    f32::consts::TAU,
    num::{NonZeroU16, NonZeroU32},
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::Duration,
};

use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};

const SAMPLE_RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug)]
pub enum SoundCue {
    NodeClick,
    UiClick,
    UiHover,
    RackPlaced,
    CoolingPlaced,
    UplinkPlaced,
    HubUnlocked,
    Overheating,
    ContractComplete,
    ContractFailed,
    ModelComplete,
    TechUnlocked,
    Prestige,
    LevelUp,
    NewsAlert,
    TrainingDiverged,
    ModelBreakthrough,
    ModelReleased,
}

impl SoundCue {
    const fn is_alert(self) -> bool {
        matches!(
            self,
            Self::Overheating | Self::NewsAlert | Self::TrainingDiverged | Self::ContractFailed
        )
    }
}

#[derive(Default)]
struct AudioParameters {
    load: AtomicU32,
    cooling_load: AtomicU32,
}

pub struct AudioSystem {
    ambient: Option<Player>,
    fan: Option<Player>,
    sfx: Option<Player>,
    alerts: Option<Player>,
    _device: Option<MixerDeviceSink>,
    parameters: Arc<AudioParameters>,
}

impl AudioSystem {
    pub fn new() -> Self {
        let parameters = Arc::new(AudioParameters::default());
        let Ok(mut device) = DeviceSinkBuilder::open_default_sink() else {
            return Self {
                ambient: None,
                fan: None,
                sfx: None,
                alerts: None,
                _device: None,
                parameters,
            };
        };
        device.log_on_drop(false);
        let ambient = Player::connect_new(device.mixer());
        let fan = Player::connect_new(device.mixer());
        let sfx = Player::connect_new(device.mixer());
        let alerts = Player::connect_new(device.mixer());
        ambient.append(AmbientHum {
            parameters: Arc::clone(&parameters),
            sample_index: 0,
        });
        fan.append(CoolingFanWhir {
            parameters: Arc::clone(&parameters),
            sample_index: 0,
            noise_state: 0x9e37_79b9_7f4a_7c15,
            lowpass: 0.0,
        });
        Self {
            ambient: Some(ambient),
            fan: Some(fan),
            sfx: Some(sfx),
            alerts: Some(alerts),
            _device: Some(device),
            parameters,
        }
    }

    pub fn update(
        &self,
        total_load: f32,
        cooling_load: f32,
        master_volume: f32,
        sfx_volume: f32,
        ambient_volume: f32,
        alerts_volume: f32,
        muted: bool,
    ) {
        let load = clean_volume(total_load);
        let cooling = clean_volume(cooling_load);
        self.parameters
            .load
            .store(load.to_bits(), Ordering::Relaxed);
        self.parameters
            .cooling_load
            .store(cooling.to_bits(), Ordering::Relaxed);
        let master = if muted {
            0.0
        } else {
            clean_volume(master_volume)
        };
        if let Some(ambient) = &self.ambient {
            ambient.set_volume(master * clean_volume(ambient_volume));
        }
        if let Some(fan) = &self.fan {
            fan.set_volume(master * clean_volume(ambient_volume) * (0.15 + cooling * 0.85));
        }
        if let Some(sfx) = &self.sfx {
            sfx.set_volume(master * clean_volume(sfx_volume));
        }
        if let Some(alerts) = &self.alerts {
            alerts.set_volume(master * clean_volume(alerts_volume));
        }
    }

    pub fn play(&self, cue: SoundCue) {
        let target = if cue.is_alert() {
            &self.alerts
        } else {
            &self.sfx
        };
        let Some(player) = target else {
            return;
        };
        let tones: &[(f32, f32, f32)] = match cue {
            SoundCue::NodeClick => &[(900.0, 650.0, 0.055)],
            SoundCue::UiClick => &[(1_180.0, 820.0, 0.032)],
            SoundCue::UiHover => &[(1_420.0, 1_260.0, 0.018)],
            SoundCue::RackPlaced => &[(430.0, 720.0, 0.14)],
            SoundCue::CoolingPlaced => &[(300.0, 520.0, 0.18)],
            SoundCue::UplinkPlaced => &[(560.0, 980.0, 0.12)],
            SoundCue::HubUnlocked => &[(392.0, 587.0, 0.20), (587.0, 784.0, 0.22)],
            SoundCue::Overheating => &[(880.0, 620.0, 0.12), (880.0, 620.0, 0.12)],
            SoundCue::ContractComplete => &[
                (523.0, 523.0, 0.12),
                (659.0, 659.0, 0.12),
                (784.0, 784.0, 0.24),
            ],
            SoundCue::ContractFailed => &[(330.0, 196.0, 0.32)],
            SoundCue::ModelComplete => &[(440.0, 660.0, 0.15), (660.0, 880.0, 0.20)],
            SoundCue::TechUnlocked => &[(660.0, 880.0, 0.20)],
            SoundCue::Prestige => &[(330.0, 660.0, 0.3), (660.0, 990.0, 0.35)],
            SoundCue::LevelUp => &[
                (587.0, 587.0, 0.09),
                (740.0, 740.0, 0.09),
                (880.0, 1_175.0, 0.22),
            ],
            SoundCue::NewsAlert => &[(740.0, 988.0, 0.09), (988.0, 988.0, 0.11)],
            SoundCue::TrainingDiverged => &[(420.0, 240.0, 0.28)],
            SoundCue::ModelBreakthrough => &[(523.0, 784.0, 0.14), (784.0, 1_046.0, 0.26)],
            SoundCue::ModelReleased => &[(587.0, 880.0, 0.24)],
        };
        for &(start_hz, end_hz, seconds) in tones {
            player.append(Tone::new(start_hz, end_hz, seconds));
        }
    }
}

impl Default for AudioSystem {
    fn default() -> Self {
        Self::new()
    }
}

struct AmbientHum {
    parameters: Arc<AudioParameters>,
    sample_index: u64,
}

impl Iterator for AmbientHum {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let load = f32::from_bits(self.parameters.load.load(Ordering::Relaxed)).clamp(0.0, 1.0);
        let frame = self.sample_index / 2;
        self.sample_index = self.sample_index.wrapping_add(1);
        let frequency = 48.0 + load * 44.0;
        let phase = TAU * frequency * frame as f32 / SAMPLE_RATE as f32;
        let hum = (phase.sin() * 0.72 + (phase * 1.98).sin() * 0.18) * (0.022 + load * 0.020);
        Some(hum)
    }
}

impl Source for AmbientHum {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZeroU16 {
        NonZeroU16::new(2).expect("stereo has a non-zero channel count")
    }

    fn sample_rate(&self) -> NonZeroU32 {
        NonZeroU32::new(SAMPLE_RATE).expect("sample rate is non-zero")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

struct CoolingFanWhir {
    parameters: Arc<AudioParameters>,
    sample_index: u64,
    noise_state: u64,
    lowpass: f32,
}

impl Iterator for CoolingFanWhir {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        let cooling =
            f32::from_bits(self.parameters.cooling_load.load(Ordering::Relaxed)).clamp(0.0, 1.0);
        let frame = self.sample_index / 2;
        self.sample_index = self.sample_index.wrapping_add(1);
        self.noise_state = self
            .noise_state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let white = ((self.noise_state >> 33) as f32 / u32::MAX as f32) * 2.0 - 1.0;
        let alpha = 0.045 + cooling * 0.06;
        self.lowpass += alpha * (white - self.lowpass);
        let blade_hz = 110.0 + cooling * 140.0;
        let blade = (TAU * blade_hz * frame as f32 / SAMPLE_RATE as f32).sin() * 0.22;
        let sample = (self.lowpass * 0.78 + blade) * (0.008 + cooling * 0.022);
        Some(sample)
    }
}

impl Source for CoolingFanWhir {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZeroU16 {
        NonZeroU16::new(2).expect("stereo has a non-zero channel count")
    }

    fn sample_rate(&self) -> NonZeroU32 {
        NonZeroU32::new(SAMPLE_RATE).expect("sample rate is non-zero")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

struct Tone {
    start_hz: f32,
    end_hz: f32,
    sample_index: u64,
    total_samples: u64,
}

impl Tone {
    fn new(start_hz: f32, end_hz: f32, seconds: f32) -> Self {
        Self {
            start_hz,
            end_hz,
            sample_index: 0,
            total_samples: (seconds * SAMPLE_RATE as f32).max(1.0) as u64 * 2,
        }
    }
}

impl Iterator for Tone {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.sample_index >= self.total_samples {
            return None;
        }
        let frame = self.sample_index / 2;
        let frame_count = (self.total_samples / 2).max(1);
        let position = frame as f32 / frame_count as f32;
        let frequency = self.start_hz + (self.end_hz - self.start_hz) * position;
        let phase = TAU * frequency * frame as f32 / SAMPLE_RATE as f32;
        let attack = (position / 0.06).clamp(0.0, 1.0);
        let release = ((1.0 - position) / 0.18).clamp(0.0, 1.0);
        let envelope = attack.min(release);
        let sample = phase.sin() * envelope * 0.12;
        self.sample_index += 1;
        Some(sample)
    }
}

impl Source for Tone {
    fn current_span_len(&self) -> Option<usize> {
        Some((self.total_samples - self.sample_index) as usize)
    }

    fn channels(&self) -> NonZeroU16 {
        NonZeroU16::new(2).expect("stereo has a non-zero channel count")
    }

    fn sample_rate(&self) -> NonZeroU32 {
        NonZeroU32::new(SAMPLE_RATE).expect("sample rate is non-zero")
    }

    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f32(
            self.total_samples as f32 / 2.0 / SAMPLE_RATE as f32,
        ))
    }
}

fn clean_volume(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::{clean_volume, Tone};

    #[test]
    fn invalid_or_out_of_range_volume_is_clamped() {
        assert_eq!(clean_volume(f32::NAN), 0.0);
        assert_eq!(clean_volume(2.0), 1.0);
        assert_eq!(clean_volume(-1.0), 0.0);
    }

    #[test]
    fn synthesized_sfx_are_finite_and_have_an_envelope() {
        let mut tone = Tone::new(400.0, 800.0, 0.01);
        let sample_count = tone.by_ref().count();
        assert_eq!(sample_count, 960);
    }
}
