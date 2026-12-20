use super::*;
use interaction::{InputEvent, Key, SpecialKey};

fn evaluation(c: &Component) -> StableEvaluation {
    StableEvaluation {
        tool: c.tool.id.clone(),
        properties: c.properties.clone(),
        inputs: c
            .tool
            .ports
            .iter()
            .map(|p| Signal {
                width: p.width,
                value: 0,
                unknown: 0,
                error: 0,
            })
            .collect(),
        state: vec![],
    }
}

fn tick(e: &mut StableEvaluation, values: &[u32]) -> StableOutputs {
    for (s, &v) in e.inputs[2..].iter_mut().zip(values) {
        s.value = v;
    }
    for clock in [0, 1] {
        e.inputs[0].value = clock;
        let Response::StableTransition(next) = handle(Request::StableTransition(e.clone())) else {
            panic!("transition failed")
        };
        e.state = next.state;
    }
    let Response::StableOutputs(out) = handle(Request::StableOutputs(e.clone())) else {
        panic!("outputs failed")
    };
    out
}

#[test]
fn held_reset_is_a_fixed_point_and_bad_state_is_rejected() {
    for c in model::manifest().components() {
        let mut e = evaluation(&c);
        e.inputs[1].value = 1;
        let cfg = StableConfig {
            tool: e.tool.clone(),
            properties: e.properties.clone(),
        };
        let sample = |state: &[u8]| {
            stable_frame(&cfg, frame::Operation::Transition, &e.inputs, state, false)
        };
        let frame::Output::Transition(first) = sample(&[]).unwrap() else {
            unreachable!()
        };
        assert!(first.fixed_point && first.outputs_changed);
        let frame::Output::Transition(second) = sample(&first.state).unwrap() else {
            unreachable!()
        };
        assert_eq!(first.state, second.state);
        assert!(!second.outputs_changed);
        assert!(sample(&[1, 3, 0]).is_err());
        assert!(sample(&vec![1; MAX_STATE]).is_err());
        let Response::StableOutputs(outputs) = handle(Request::StableOutputs(StableEvaluation {
            tool: cfg.tool.clone(),
            properties: cfg.properties.clone(),
            inputs: e.inputs.clone(),
            state: second.state.clone(),
        })) else {
            unreachable!()
        };
        assert_eq!(
            frame::Output::Outputs(outputs),
            stable_frame(
                &cfg,
                frame::Operation::Outputs,
                &e.inputs,
                &second.state,
                false
            )
            .unwrap()
        );
        assert!(
            serde_json::to_vec(&Response::StableTransition(second))
                .unwrap()
                .len()
                < MAX_MESSAGE
        );
    }
}

#[test]
fn text_controls_reverse_video_and_cursor_visibility() {
    let mut e = evaluation(&model::manifest().components()[0]);
    let cfg = StableConfig {
        tool: e.tool.clone(),
        properties: e.properties.clone(),
    };
    for &b in b"\x1b[?25l\x1b[93;101;7m\tA\x08B\r\n\x1b[27;22;39;49mA\x1b[999;999H\x1b[?25h" {
        tick(&mut e, &[1, 1, 0, b.into()]);
    }
    let raster::Output::Image(image) = raster(&cfg, &e.state, None).unwrap() else {
        unreachable!()
    };
    let pixel = |x: usize, y: usize| image.pixels.as_chunks::<4>().0[y * 480 + x];
    assert_eq!(pixel(48, 0), [255, 255, 85, 255]);
    assert_eq!(pixel(48, 1), [255, 85, 85, 255]);
    assert_eq!(pixel(1, 11), [170, 170, 170, 255]);
    assert_eq!(pixel(474, 248), [170, 170, 170, 255]);
    let before = image.revision;
    for &b in b"\x1b[31;1m" {
        tick(&mut e, &[1, 1, 0, b.into()]);
    }
    assert_eq!(
        raster(&cfg, &e.state, Some(before)).unwrap(),
        raster::Output::Unchanged(before)
    );
    assert!(e.state.len() <= 8192);
}

#[test]
fn offscreen_slots_reuse_and_empty_rect_preserve_scanout() {
    let mut e = evaluation(&model::manifest().components()[1]);
    let cfg = StableConfig {
        tool: e.tool.clone(),
        properties: e.properties.clone(),
    };
    tick(&mut e, &[1, 0, 1, 15, 8, 12]);
    for j in 0..129 {
        tick(&mut e, &[0, 1, 1, 15, 19200 + 4 * j, j + 1]);
    }
    assert_eq!(
        tick(&mut e, &[0, 1, 0, 0, 19200 + 4 * 128, 0]).outputs[8].value,
        0
    );
    tick(&mut e, &[0, 1, 1, 15, 19200, 0]);
    tick(&mut e, &[0, 1, 1, 15, 19200 + 4 * 128, 5]);
    assert_eq!(
        tick(&mut e, &[0, 1, 0, 0, 19200 + 4 * 128, 0]).outputs[8].value,
        5
    );
    assert_eq!(
        raster(&cfg, &e.state, Some(0)).unwrap(),
        raster::Output::Unchanged(0)
    );
}

#[test]
fn all_special_and_control_codes_are_distinct_and_raw_input_is_checked() {
    let mut q = VecDeque::new();
    for key in [
        SpecialKey::ArrowUp,
        SpecialKey::ArrowDown,
        SpecialKey::ArrowLeft,
        SpecialKey::ArrowRight,
        SpecialKey::Home,
        SpecialKey::End,
        SpecialKey::Delete,
        SpecialKey::Backspace,
        SpecialKey::Tab,
        SpecialKey::Enter,
        SpecialKey::Escape,
    ] {
        keyboard::action(&mut q, "input", &InputEvent::Special { key }.argument()).unwrap();
    }
    assert_eq!(q, [128, 129, 130, 131, 132, 133, 134, 8, 9, 10, 27]);
    q.clear();
    for key in Key::ALL.into_iter().filter(|k| k.is_letter()) {
        keyboard::action(&mut q, "input", &InputEvent::Ctrl { key }.argument()).unwrap();
    }
    assert!(q.into_iter().eq(1..=26));
    for bad in ["a", "gg", "0x12"] {
        assert!(keyboard::action(&mut VecDeque::new(), "keys_hex", bad).is_err());
    }
}

#[test]
fn rtc_rolls_epoch_and_keeps_64_bit_cycles() {
    let mut e = evaluation(&model::manifest().components()[3]);
    e.properties
        .insert("base_epoch".into(), u32::MAX.to_string());
    let mut rtc = Clock::default();
    for _ in 0..999_999 {
        rtc.tick(&e.properties);
    }
    e.inputs[2].value = 1;
    e.inputs[3].value = 1;
    assert_eq!(rtc.outputs(&e.properties, &e.inputs, false).0, u32::MAX);
    assert!(rtc.tick(&e.properties));
    assert_eq!(rtc.outputs(&e.properties, &e.inputs, false).0, 0);
    let mut bytes = rtc.as_bytes().to_vec();
    bytes[..8].copy_from_slice(&(u64::from(u32::MAX) * 1000 + 999).to_le_bytes());
    let mut rtc = Clock::read_from_bytes(&bytes).unwrap();
    e.inputs[3].value = 0;
    assert_eq!(rtc.outputs(&e.properties, &e.inputs, false).0, u32::MAX);
    assert!(rtc.tick(&e.properties));
    assert_eq!(rtc.outputs(&e.properties, &e.inputs, false).0, 0);
}

#[test]
fn unknown_clock_never_synthesizes_a_rising_edge() {
    let mut e = evaluation(&model::manifest().components()[4]);
    e.inputs[2].value = 1;
    e.inputs[3].value = 1;
    e.inputs[4].value = 2;
    e.inputs[5].value = 1;
    let mut state = State::decode(model::tool(&e.tool).unwrap(), &[]).unwrap();
    for (value, unknown) in [(0, 0), (0, 1), (1, 0)] {
        e.inputs[0].value = value;
        e.inputs[0].unknown = unknown;
        assert!(!state.sample(&e.inputs, &e.properties).unwrap());
    }
    e.state = state.encode();
    assert_eq!(tick(&mut e, &[1, 0, 3, 0]).outputs[6].value, 0);
}

#[test]
fn audio_ring_returns_only_retained_new_commands_in_order() {
    use audio::{Command, CommandKind, Output};
    let mut e = evaluation(&model::manifest().components()[4]);
    let cfg = StableConfig {
        tool: e.tool.clone(),
        properties: e.properties.clone(),
    };
    assert_eq!(audio_frame(&cfg, 0, &[]).unwrap(), Output::None);
    for _ in 0..40 {
        tick(&mut e, &[1, 1, 2, 2]);
    }
    for previous in [0, 8, 31, 39] {
        let commands = (previous.max(8) + 1..=40)
            .map(|seq| Command {
                seq,
                kind: CommandKind::Stop,
            })
            .collect();
        assert_eq!(
            audio_frame(&cfg, previous, &e.state).unwrap(),
            Output::Events {
                latest_seq: 40,
                commands
            }
        );
    }
    assert_eq!(
        audio_frame(&cfg, 40, &e.state).unwrap(),
        Output::Unchanged(40)
    );
    assert!(audio_frame(&cfg, 41, &e.state).is_err());
    assert!(e.state.len() < 2048);
}

#[test]
fn synchronized_time_is_independent_of_cycles_and_strictly_decoded() {
    let mut e = evaluation(&model::manifest().components()[3]);
    e.inputs[2].value = 1;
    e.inputs[3].value = 1;
    let mut rtc = Clock::default();
    assert!(
        rtc.sync_wall_clock(&e.properties, r#"{"unix_seconds":1,"extra":2}"#)
            .is_err()
    );
    rtc.sync_wall_clock(&e.properties, r#"{"unix_seconds":5}"#)
        .unwrap();
    let mut bytes = rtc.as_bytes().to_vec();
    bytes[..8].copy_from_slice(&999_999u64.to_le_bytes());
    let mut rtc = Clock::read_from_bytes(&bytes).unwrap();
    rtc.tick(&e.properties);
    assert_eq!(rtc.outputs(&e.properties, &e.inputs, true).0, 5);
    rtc.set_epoch(&e.properties, "123").unwrap();
    assert_eq!(rtc.outputs(&e.properties, &e.inputs, true).0, 123);
}
