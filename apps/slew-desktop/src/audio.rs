//! One lazy output per simulation worker. Only the controller thread touches
//! device discovery, stream creation, playback and teardown.
mod synth;
#[cfg(test)]
mod tests;

use cpal::{
    BufferSize, FromSample, SampleFormat, SampleRate, SizedSample, Stream, SupportedBufferSize,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use slew_app::AudioSink;
use slew_core::plugin::api::audio::CommandKind;
use slew_sim::PluginAudioEvent;
use std::{
    ffi::OsStr,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use synth::ToneSynth;

#[derive(Default)]
pub(crate) struct AudioOutput {
    shared: Arc<Shared>,
    controller: Option<JoinHandle<()>>,
}

impl AudioOutput {
    pub(crate) fn for_session(
        test: bool,
        mode: Option<&str>,
        no_audio: Option<&OsStr>,
    ) -> Option<Self> {
        if test || mode.is_some() || no_audio.is_some_and(|v| !v.is_empty() && v != "0") {
            None
        } else {
            Some(Self::default())
        }
    }
}

#[derive(Default)]
struct Shared {
    playback: Mutex<Playback>,
    wake: Condvar,
}

#[derive(Default)]
struct Playback {
    synth: ToneSynth,
    idle_since: Option<Instant>,
    releasing: bool,
    shutdown: bool,
}

impl AudioSink for AudioOutput {
    fn push(&mut self, event: PluginAudioEvent) {
        if self.controller.is_none() && event.command.kind == CommandKind::Stop {
            return;
        }
        if self.shared.update(|synth| synth.push(event)) && self.controller.is_none() {
            let shared = self.shared.clone();
            self.controller = thread::Builder::new()
                .name("slew-audio".into())
                .spawn(move || shared.run(Duration::from_secs(5), || open(&shared)))
                .ok();
            if self.controller.is_none() {
                self.shared.shutdown();
            }
        }
    }

    fn clear(&mut self) {
        if self.controller.is_some() {
            self.shared.update(ToneSynth::clear);
        }
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        if let Some(controller) = self.controller.take() {
            self.shared.shutdown();
            let _ = controller.join();
        }
    }
}

impl Shared {
    fn shutdown(&self) {
        let mut state = self.playback.lock().unwrap();
        state.shutdown = true;
        state.synth.clear();
        self.wake.notify_one();
    }

    fn update(&self, change: impl FnOnce(&mut ToneSynth)) -> bool {
        let mut state = self.playback.lock().unwrap();
        if state.shutdown {
            return false;
        }
        let playing = state.synth.active();
        change(&mut state.synth);
        if playing != state.synth.active() {
            state.idle_since = playing.then(Instant::now);
            self.wake.notify_one();
        }
        true
    }

    fn render<T: SizedSample + FromSample<f32>>(&self, out: &mut [T], channels: usize, rate: u32) {
        // Bound lock hold time independently of the platform buffer size.
        for block in out.chunks_mut(64 * channels) {
            let mut state = self.playback.lock().unwrap();
            if state.shutdown || state.releasing || state.idle_since.is_some() {
                block.fill(T::EQUILIBRIUM);
            } else if !state.synth.fill_samples(block, channels, rate) {
                state.idle_since = Some(Instant::now());
                self.wake.notify_one();
            }
        }
    }

    fn run<S>(&self, idle: Duration, open_stream: impl Fn() -> Option<S>) {
        let mut stream = None;
        loop {
            let mut state = self.playback.lock().unwrap();
            if state.shutdown {
                return;
            }
            if stream.is_none() && state.synth.active() {
                drop(state);
                stream = open_stream();
                if stream.is_none() {
                    // Latch failure for this window. No retries on every note.
                    self.shutdown();
                    return;
                }
            } else if stream.is_some()
                && let Some(since) = state.idle_since
            {
                let remaining = idle.saturating_sub(since.elapsed());
                if remaining.is_zero() {
                    // Dropping a stream can join a callback that needs the lock.
                    // Keep its final callbacks from consuming a new stream's notes.
                    state.releasing = true;
                    drop(state);
                    drop(stream.take());
                    self.playback.lock().unwrap().releasing = false;
                } else {
                    drop(self.wake.wait_timeout(state, remaining).unwrap());
                }
            } else {
                drop(self.wake.wait(state).unwrap());
            }
        }
    }
}

fn open(shared: &Arc<Shared>) -> Option<Stream> {
    let device = cpal::default_host().default_output_device()?;
    let config = device
        .supported_output_configs()
        .ok()?
        .filter_map(|range| range.try_with_sample_rate(SampleRate(48_000)))
        .filter(|c| {
            matches!(
                c.sample_format(),
                SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16
            )
        })
        .max_by_key(|c| {
            (
                c.channels() == 2,
                c.channels() == 1,
                c.sample_format() == SampleFormat::F32,
            )
        })
        .or_else(|| device.default_output_config().ok())?;
    let create = |params| match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, params, shared),
        SampleFormat::I16 => build::<i16>(&device, params, shared),
        SampleFormat::U16 => build::<u16>(&device, params, shared),
        _ => None,
    };
    // Keep the device queue near 11 ms when supported. Some backends
    // advertise a range but accept only particular sizes within it.
    let stream = match *config.buffer_size() {
        SupportedBufferSize::Range { min, max } if (min..=max).contains(&512) => {
            let mut params = config.config();
            params.buffer_size = BufferSize::Fixed(512);
            create(params).or_else(|| create(config.config()))
        }
        _ => create(config.config()),
    }?;
    stream.play().ok()?;
    Some(stream)
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: &Arc<Shared>,
) -> Option<Stream> {
    let channels = usize::from(config.channels);
    let rate = config.sample_rate.0;
    if channels == 0 || rate == 0 {
        return None;
    }
    let playback = shared.clone();
    let errors = shared.clone();
    device
        .build_output_stream(
            &config,
            move |out: &mut [T], _| playback.render(out, channels, rate),
            move |_| errors.shutdown(),
            None,
        )
        .ok()
}
