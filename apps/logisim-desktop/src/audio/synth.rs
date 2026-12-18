//! Bounded, sample-driven voices. Only the producer allocates or frees tracks.
use cpal::{FromSample, Sample};
use logisim_core::{
    Id,
    plugin::api::audio::{CommandKind, Waveform},
};
use logisim_sim::PluginAudioEvent;
use std::{collections::VecDeque, f32::consts::TAU};

const MAX_TRACKS: usize = 16;
const MAX_QUEUE: usize = 255;
const GAIN: f32 = 0.18;

// Keep quiet voices linear and round off peaks as many voices coincide.
fn mix(sum: f32) -> f32 {
    let value = sum * GAIN;
    let excess = value.abs() - 0.8;
    if excess > 0.0 {
        (0.8 + 0.2 * (excess / 0.2).tanh()).copysign(value)
    } else {
        value
    }
}

#[derive(Default)]
pub(super) struct ToneSynth {
    tracks: Vec<Track>,
}

struct Track {
    key: (Vec<Id>, Id),
    active: Option<ActiveTone>,
    queue: VecDeque<QueuedTone>,
    phase: f32,
    lfsr: u16,
}

struct QueuedTone {
    freq_hz: u16,
    duration_ms: u16,
    waveform: Waveform,
}

struct ActiveTone {
    tone: QueuedTone,
    frame: u32,
}

impl Track {
    fn start(&mut self, tone: QueuedTone) {
        self.phase = 0.0;
        self.active = Some(ActiveTone { tone, frame: 0 });
    }

    fn sample(&mut self, rate: u32) -> f32 {
        let Some(active) = &mut self.active else {
            return 0.0;
        };
        let tone = &active.tone;
        let frames = (u64::from(tone.duration_ms) * u64::from(rate) / 1000).max(1) as u32;
        let remaining = frames - active.frame - 1;
        let signal = if tone.freq_hz == 0 {
            0.0
        } else {
            let phase = self.phase;
            let step = f32::from(tone.freq_hz) / rate as f32;
            let value = match tone.waveform {
                Waveform::Square => {
                    if phase < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                Waveform::Triangle => 4.0 * (phase - 0.5).abs() - 1.0,
                Waveform::Sine => (phase * TAU).sin(),
                Waveform::Noise => {
                    if self.lfsr & 1 == 0 {
                        -1.0
                    } else {
                        1.0
                    }
                }
            };
            if tone.waveform == Waveform::Noise {
                self.phase += (step * 8.0).min(1.0);
                if self.phase >= 1.0 {
                    self.lfsr = (self.lfsr >> 1) ^ if self.lfsr & 1 != 0 { 0xb400 } else { 0 };
                }
            } else {
                self.phase += step;
            }
            self.phase = self.phase.fract();
            // Both endpoints are zero, including for notes shorter than two ramps.
            let ramp = (rate / 500).max(1);
            let envelope = active.frame.min(remaining).min(ramp) as f32 / ramp as f32;
            value * envelope
        };
        if remaining == 0 {
            self.active = None;
            if let Some(next) = self.queue.pop_front() {
                self.start(next);
            }
        } else {
            active.frame += 1;
        }
        signal
    }
}

impl ToneSynth {
    pub(super) fn push(&mut self, event: PluginAudioEvent) {
        let key = (event.path, event.component);
        self.tracks.retain(|track| track.active.is_some());
        let CommandKind::Play {
            freq_hz,
            duration_ms,
            waveform,
        } = event.command.kind
        else {
            self.tracks.retain(|track| track.key != key);
            return;
        };
        let tone = QueuedTone {
            freq_hz,
            duration_ms,
            waveform,
        };
        if let Some(track) = self.tracks.iter_mut().find(|track| track.key == key) {
            if track.queue.len() < MAX_QUEUE {
                track.queue.push_back(tone);
            }
        } else if self.tracks.len() < MAX_TRACKS {
            let mut track = Track {
                key,
                active: None,
                queue: VecDeque::new(),
                phase: 0.0,
                lfsr: 0xace1,
            };
            track.start(tone);
            self.tracks.push(track);
        }
    }

    pub(super) fn clear(&mut self) {
        self.tracks.clear();
    }

    pub(super) fn active(&self) -> bool {
        self.tracks.iter().any(|track| track.active.is_some())
    }

    pub(super) fn fill_samples<T: Sample + FromSample<f32>>(
        &mut self,
        out: &mut [T],
        channels: usize,
        sample_rate: u32,
    ) -> bool {
        for frame in out.chunks_mut(channels) {
            let sum: f32 = self.tracks.iter_mut().map(|t| t.sample(sample_rate)).sum();
            frame.fill(T::from_sample(mix(sum)));
        }
        self.active()
    }
}
