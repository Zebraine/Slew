use super::*;
use slew_core::plugin::api::audio::{Command, Waveform};
use std::sync::mpsc;

const RATE: u32 = 48_000;

#[test]
fn only_interactive_sessions_without_an_opt_out_get_an_audio_output() {
    assert!(AudioOutput::for_session(true, None, None).is_none());
    for mode in ["probe", "metrics-fit", "sunset"] {
        assert!(AudioOutput::for_session(false, Some(mode), None).is_none());
    }
    for value in ["1", "yes"] {
        assert!(AudioOutput::for_session(false, None, Some(OsStr::new(value))).is_none());
    }
    for value in [None, Some(OsStr::new("")), Some(OsStr::new("0"))] {
        let output = AudioOutput::for_session(false, None, value).unwrap();
        assert!(output.controller.is_none());
    }
}

fn event(path: u64, kind: CommandKind) -> PluginAudioEvent {
    PluginAudioEvent {
        path: vec![path],
        component: 42,
        command: Command { seq: 1, kind },
    }
}

fn play(freq_hz: u16, duration_ms: u16, waveform: Waveform) -> CommandKind {
    CommandKind::Play {
        freq_hz,
        duration_ms,
        waveform,
    }
}

#[test]
fn waveforms_and_stereo_envelope_are_sample_accurate() {
    let h = std::f32::consts::FRAC_1_SQRT_2;
    for (wave, cycle) in [
        (Waveform::Square, [1., 1., 1., 1., -1., -1., -1., -1.]),
        (Waveform::Triangle, [1., 0.5, 0., -0.5, -1., -0.5, 0., 0.5]),
        (Waveform::Sine, [0., h, 1., h, 0., -h, -1., -h]),
        (Waveform::Noise, [-1., 1., -1., 1., 1., 1., -1., -1.]),
    ] {
        let mut synth = ToneSynth::default();
        synth.push(event(0, play(6000, 10, wave)));
        let mut pcm = [0.0f32; 960];
        assert!(!synth.fill_samples(&mut pcm, 2, RATE));
        for (i, pair) in pcm.as_chunks::<2>().0.iter().enumerate() {
            assert_eq!(pair[0], pair[1]);
            let envelope = i.min(479 - i).min(96) as f32 / 96.;
            assert!(pair[0].abs() <= 0.18 * envelope + 1e-6);
            if wave == Waveform::Square {
                assert!((pair[0].abs() - 0.18 * envelope).abs() < 1e-6);
            }
            if (96..104).contains(&i) {
                assert!(
                    (pair[0] - 0.18 * cycle[i - 96]).abs() < 1e-6,
                    "{wave:?} at {i}"
                );
            }
        }
    }
}

#[test]
fn queued_notes_and_silent_rests_advance_across_callback_boundaries() {
    let mut synth = ToneSynth::default();
    for freq in [20, 0, 3000] {
        synth.push(event(0, play(freq, 5, Waveform::Square)));
    }
    let mut out = [1.0f32; 721];
    assert!(synth.fill_samples(&mut out[..275], 1, RATE));
    assert!(synth.fill_samples(&mut out[275..719], 1, RATE));
    assert!(!synth.fill_samples(&mut out[719..], 1, RATE));
    assert_eq!(out[100], 0.18);
    assert_eq!(&out[239..481], &[0.; 242]);
    assert_eq!(out[480 + 104], -0.18);
    assert_eq!(&out[719..], &[0.; 2]);
}

#[test]
fn stop_targets_one_instance_and_clear_cuts_all_tracks() {
    let mut synth = ToneSynth::default();
    for path in [0, 1, 0] {
        synth.push(event(path, play(20, 10, Waveform::Square)));
    }
    let mut block = [0.0f32; 128];
    assert!(synth.fill_samples(&mut block, 1, RATE));
    assert_eq!(block[127], 0.36);
    synth.push(event(0, CommandKind::Stop));
    assert!(synth.fill_samples(&mut block, 1, RATE));
    assert_eq!(block, [0.18; 128]);
    synth.clear();
    assert!(!synth.fill_samples(&mut block, 1, RATE));
    assert_eq!(block, [0.; 128]);
}

#[test]
fn track_and_queue_limits_bound_playback_and_release_finished_slots() {
    let mut synth = ToneSynth::default();
    for path in 0..17 {
        synth.push(event(path, play(20, 10, Waveform::Square)));
    }
    let mut block = [0.0f32; 128];
    assert!(synth.fill_samples(&mut block, 1, RATE));
    assert!((0.9..=1.0).contains(&block[127]));
    for path in 0..16 {
        synth.push(event(path, CommandKind::Stop));
    }
    assert!(!synth.active());
    for _ in 0..257 {
        synth.push(event(0, play(20, 1, Waveform::Square)));
    }
    assert!(synth.fill_samples(&mut [0.0f32; 256 * 48 - 1], 1, RATE));
    assert!(!synth.fill_samples(&mut [0.0f32], 1, RATE));
    assert!(!synth.active());
    synth.push(event(17, play(20, 8, Waveform::Square)));
    assert!(synth.fill_samples(&mut block, 1, RATE));
}

#[test]
fn integer_outputs_use_native_midpoints_and_signed_amplitudes() {
    let shared = Shared::default();
    shared.update(|s| s.push(event(0, play(20, 10, Waveform::Square))));
    let mut signed = [0i16; 128];
    shared.render(&mut signed, 1, RATE);
    assert_eq!((signed[0], signed[127]), (0, 5898));
    let mut unsigned = [0u16; 128];
    shared.render(&mut unsigned, 1, RATE);
    assert_eq!(unsigned[0], 32768 + 5898);
    shared.update(ToneSynth::clear);
    shared.render(&mut unsigned, 1, RATE);
    assert_eq!(unsigned, [32768; 128]);
}

#[test]
fn output_is_lazy_and_failed_open_latches_silence() {
    let mut output = AudioOutput::default();
    output.push(event(0, CommandKind::Stop));
    output.clear();
    assert!(output.controller.is_none());
    let shared = output.shared.clone();
    shared.update(|s| s.push(event(0, play(20, 5, Waveform::Sine))));
    shared.run(Duration::ZERO, || None::<()>);
    shared.update(|s| s.push(event(0, play(20, 5, Waveform::Sine))));
    assert!(!shared.playback.lock().unwrap().synth.active());
}

#[test]
fn idle_stream_is_released_reopened_and_joined_on_shutdown() {
    struct StreamGuard(mpsc::Sender<bool>, Arc<Shared>);
    impl Drop for StreamGuard {
        fn drop(&mut self) {
            // A note arrives while the backend finishes its final callback.
            self.1
                .update(|s| s.push(event(0, play(440, 1, Waveform::Sine))));
            let mut out = [1.0f32; 48];
            self.1.render(&mut out, 1, RATE);
            assert_eq!(out, [0.; 48]);
            self.0.send(false).unwrap();
        }
    }
    let (tx, rx) = mpsc::channel();
    let shared = Arc::new(Shared::default());
    let driver = shared.clone();
    let controller = thread::spawn(move || {
        driver.run(Duration::from_millis(10), || {
            tx.send(true).unwrap();
            Some(StreamGuard(tx.clone(), driver.clone()))
        })
    });
    let next = || rx.recv_timeout(Duration::from_secs(2)).unwrap();
    shared.update(|s| s.push(event(0, play(440, 1, Waveform::Sine))));
    assert!(next());
    shared.render(&mut [0.0f32; 48], 1, RATE);
    assert!(!next());
    assert!(next());
    shared.shutdown();
    assert!(!next());
    controller.join().unwrap();
}
