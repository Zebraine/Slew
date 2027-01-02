use super::*;
use crate::ProjectSimulator;
use slew_core::{Point, Project};
fn settle(s: &mut Simulator) {
    s.settle().unwrap();
    assert_eq!(s.pending_count(), 0);
    assert!(!s.limited());
}

#[test]
fn chained_decoders_read_the_same_committed_segments_in_either_order() {
    let mut circuit = Circuit::default();
    let kind = Kind::Plexer(slew_core::Plexer::DisplayDecoder);
    let mut source = Component::new(kind, Point::new(100, 100));
    source.plexing.multibit = true;
    let mut sink = Component::new(kind, Point::new(200, 100));
    sink.plexing.multibit = false;
    // Segment A drives the low bit of the second decoder, with all other bits low.
    circuit.add_wire(source.ports()[0], sink.ports()[SEGMENTS]);
    for at in &sink.ports()[SEGMENTS + 1..SEGMENTS + 4] {
        circuit.add_component(Component::new(Kind::Ground, *at));
    }
    let mut data = Component::new(Kind::Pin, source.ports()[SEGMENTS]);
    data.bits = 4;
    let pin = circuit.add_component(data);
    let a = circuit.add_component(source);
    let b = circuit.add_component(sink);
    let digit = |sim: &Simulator, id| {
        Value::from_bits(sim.display_decoders[&id].iter().map(|v| v.bit(0))).number()
    };
    for _ in 0..2 {
        let mut sim = Simulator::default();
        sim.synchronize(&circuit);
        settle(&mut sim);
        assert_eq!((digit(&sim, a), digit(&sim, b)), (Some(0x3f), Some(6)));
        sim.set_input(pin, 1);
        assert!(sim.commit_pending());
        assert_eq!(sim.schedule_decoders(false, None), (2, true));
        assert_eq!((digit(&sim, a), digit(&sim, b)), (Some(6), Some(6)));
        assert!(sim.commit_pending());
        assert_eq!(sim.schedule_decoders(false, None), (2, true));
        assert_eq!((digit(&sim, a), digit(&sim, b)), (Some(6), Some(0x3f)));
        assert_eq!(sim.schedule_decoders(false, None), (2, false));
        circuit.components.reverse();
    }
}

#[test]
fn rgb_intensities_and_partial_unknowns_only_disable_the_affected_channel() {
    let mut c = Component::new(Kind::RgbLed, Point::ZERO);
    for multi in [false, true] {
        c.io.rgb_multibit = multi;
        let width = if multi { 8 } else { 1 };
        for v in [0, 1, 18, 64, 128, 255] {
            let p = [
                Value::known(width, v),
                Value::known(width, 1),
                Value::known(width, 0),
            ];
            assert_eq!(
                rgb(&c, &p),
                if multi {
                    [v as u8, 1, 0]
                } else {
                    [if v & 1 == 1 { 255 } else { 0 }, 255, 0]
                }
            );
        }
        for i in 0..3 {
            for bit in [Bit::Unknown, Bit::Error] {
                let mut p = [Value::known(width, 255); 3];
                p[i] = Value::from_bits(
                    (0..width).map(|j| if j == width / 2 { bit } else { Bit::One }),
                );
                let mut expected = [255; 3];
                expected[i] = 0;
                assert_eq!(rgb(&c, &p), expected);
            }
        }
    }
}
#[test]
fn matrix_modes_have_distinct_observed_bit_order_and_select_priority() {
    let mut c = Component::new(Kind::DotMatrix, Point::ZERO);
    c.io.matrix_columns = 3;
    c.io.matrix_rows = 4;
    let render = |cells: Vec<Bit>| {
        cells
            .into_iter()
            .map(|b| match b {
                Bit::One => '1',
                Bit::Zero => '0',
                _ => 'E',
            })
            .collect::<String>()
    };
    assert_eq!(
        render(matrix(
            &c,
            &[Value::known(4, 1), Value::known(4, 2), Value::known(4, 4)]
        )),
        "000001010100"
    );
    c.io.matrix_input = MatrixInput::Rows;
    assert_eq!(
        render(matrix(
            &c,
            &[
                Value::known(3, 1),
                Value::known(3, 2),
                Value::known(3, 4),
                Value::known(3, 7)
            ]
        )),
        "001010100111"
    );
    c.io.matrix_input = MatrixInput::Select;
    assert_eq!(
        render(matrix(&c, &[Value::known(3, 1), Value::known(4, 2)])),
        "000000100000"
    );
    for bit in [Bit::Unknown, Bit::Error] {
        assert_eq!(
            render(matrix(&c, &[Value::filled(3, bit), Value::known(4, 0)])),
            "000000000000"
        );
        assert_eq!(
            render(matrix(&c, &[Value::known(3, 0), Value::filled(4, bit)])),
            "EEEEEEEEEEEE"
        );
        assert_eq!(
            render(matrix(&c, &[Value::filled(3, bit), Value::known(4, 7)])),
            "000EEEEEEEEE"
        );
    }
    c.io.matrix_columns = 4;
    c.io.matrix_rows = 4;
    let partial = Value::from_bits([Bit::One, Bit::Zero, Bit::Unknown, Bit::One].into_iter());
    let select = Value::from_bits([Bit::One, Bit::Unknown, Bit::Zero, Bit::One].into_iter());
    assert_eq!(render(matrix(&c, &[partial, select])), "10E10000EEEE10E1");
    for mode in MatrixInput::ALL {
        c.io.matrix_input = mode;
        c.io.matrix_columns = 32;
        c.io.matrix_rows = 32;
        let ports = vec![Value::known(32, 0x80000001); c.ports().len()];
        let cells = matrix(&c, &ports);
        assert_eq!(cells.len(), 1024);
        assert_eq!(
            cells.iter().filter(|b| **b == Bit::One).count(),
            if mode == MatrixInput::Select { 4 } else { 64 }
        );
    }
}
fn fixture(persistence: u32) -> (Circuit, Id, Id) {
    let mut c = Circuit::default();
    let mut m = Component::new(Kind::DotMatrix, Point::new(200, 200));
    m.io.matrix_columns = 1;
    m.io.matrix_rows = 1;
    m.io.matrix_persistence = persistence;
    let display = c.add_component(m);
    let pin = c.add_component(Component::new(Kind::Pin, Point::new(200, 200)));
    (c, display, pin)
}

#[test]
fn zero_persistence_observes_live_ports_across_checkpoints_without_sampling() {
    let (circuit, display, pin) = fixture(0);
    let mut project = Project::default();
    project.main_circuit_mut().circuit = circuit;
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&project, project.main);
    assert_eq!(sim.settle().unwrap().sampled_components, 0);
    let off = sim.visible_output_fingerprint();
    sim.set_input(pin, 1);
    assert_eq!(sim.settle().unwrap().sampled_components, 0);
    let on = sim.visible_output_fingerprint();
    assert_ne!(off, on);
    let check = |sim: &ProjectSimulator, bit, fingerprint| {
        let view = sim.view(&[]).unwrap();
        assert!(view.matrices.is_empty());
        assert_eq!(view.matrix_cells(display), Some(vec![bit]));
        assert_eq!(sim.visible_output_fingerprint(), fingerprint);
        assert_eq!(sim.quiescence_period(), Some(1));
    };
    check(&sim, Bit::One, on);
    let saved = sim.checkpoint().unwrap();
    sim.set_input(pin, 0);
    sim.settle().unwrap();
    check(&sim, Bit::Zero, off);
    sim.restore(&saved).unwrap();
    check(&sim, Bit::One, on);
    sim.set_input(pin, 0);
    sim.settle().unwrap();
    check(&sim, Bit::Zero, off);
}

#[test]
fn persistence_edits_reenable_and_disable_tracking_on_a_settled_plan() {
    let (mut circuit, display, pin) = fixture(0);
    let mut sim = Simulator::default();
    sim.synchronize(&circuit);
    settle(&mut sim);
    assert!(matches!(sim.stable_plan, Some(Ok(_))));
    assert_eq!(sim.update_displays(None), (0, false));

    circuit.components[0].io.matrix_persistence = 3;
    assert!(!sim.synchronize(&circuit));
    assert!(matches!(sim.stable_plan, Some(Ok(_))));
    // No intervening tick can sample the high input on behalf of Stable.
    for value in [1, 0] {
        sim.set_input(pin, value);
        assert_eq!(sim.settle().unwrap().sampled_components, 1);
    }
    assert_eq!(sim.matrices[&display].until, [3]);
    assert_eq!(sim.matrix_cells(display), Some(vec![Bit::One]));
    circuit.components[0].io.matrix_persistence = 0;
    assert!(!sim.synchronize(&circuit));
    assert!(sim.matrices.is_empty());
    assert_eq!(sim.matrix_cells(display), Some(vec![Bit::Zero]));
    sim.set_input(pin, 1);
    assert_eq!(sim.settle().unwrap().sampled_components, 0);
    assert_eq!(sim.matrix_cells(display), Some(vec![Bit::One]));
}

#[test]
fn mixed_matrices_sample_only_affected_persistent_inputs() {
    let (mut circuit, live, a) = fixture(0);
    let mut matrix = Component::new(Kind::DotMatrix, Point::ZERO);
    matrix.io.matrix_columns = 1;
    matrix.io.matrix_rows = 1;
    matrix.io.matrix_persistence = 3;
    let held = circuit.add_component(matrix);
    let b = circuit.add_component(Component::new(Kind::Pin, Point::ZERO));
    let mut sim = Simulator::default();
    sim.synchronize(&circuit);
    settle(&mut sim);
    assert_eq!(sim.matrices.keys().copied().collect::<Vec<_>>(), [held]);
    sim.set_input(a, 1);
    assert_eq!(sim.settle().unwrap().sampled_components, 0);
    sim.set_input(b, 1);
    assert_eq!(sim.settle().unwrap().sampled_components, 1);
    assert_eq!(sim.update_displays(None), (1, false));
    sim.set_input(a, 0);
    sim.set_input(b, 0);
    assert_eq!(sim.settle().unwrap().sampled_components, 1);
    assert_eq!(sim.matrix_cells(live), Some(vec![Bit::Zero]));
    assert_eq!(sim.matrix_cells(held), Some(vec![Bit::One]));
}

#[test]
fn packed_persistence_matches_four_state_pixels_and_exact_expiration_changes() {
    for mode in MatrixInput::ALL {
        for (cols, rows) in [(5, 7), (32, 32)] {
            let mut circuit = Circuit::default();
            let mut matrix_component = Component::new(Kind::DotMatrix, Point::ZERO);
            matrix_component.io.matrix_input = mode;
            matrix_component.io.matrix_columns = cols;
            matrix_component.io.matrix_rows = rows;
            matrix_component.io.matrix_persistence = 3;
            let id = circuit.add_component(matrix_component);
            let c = circuit.component(id).unwrap();
            let mut sim = Simulator::default();
            sim.synchronize(&circuit);
            settle(&mut sim);
            let mut expected = vec![0; usize::from(cols) * usize::from(rows)];
            for pattern in 0..7 {
                sim.display_ticks = if pattern == 6 { u64::MAX - 1 } else { pattern };
                let ports: Vec<_> = (0..c.ports().len())
                    .map(|i| {
                        let width = c.port_width(i).unwrap();
                        let value = match pattern {
                            0 => Value::known(width, 1 << (i % usize::from(width))),
                            1 | 6 => Value::filled(width, Bit::One),
                            2 => Value::from_bits((0..width).map(|b| {
                                [Bit::Unknown, Bit::Error, Bit::Zero, Bit::One]
                                    [(i + usize::from(b)) % 4]
                            })),
                            3 => Value::filled(width, if i == 0 { Bit::Zero } else { Bit::One }),
                            4 => Value::filled(width, if i == 0 { Bit::One } else { Bit::Zero }),
                            _ => Value::filled(width, Bit::Error),
                        };
                        sim.values[sim.network.ports[&(id, i)]] = value;
                        value
                    })
                    .collect();
                let before = expected.clone();
                for (until, bit) in expected.iter_mut().zip(matrix(c, &ports)) {
                    if bit == Bit::One {
                        *until = sim.display_ticks.saturating_add(3);
                    }
                }
                assert_eq!(sim.update_displays(None), (1, expected != before));
                assert_eq!(
                    sim.matrices[&id].until, expected,
                    "{mode:?} pattern {pattern}"
                );
                assert_eq!(sim.update_displays(None), (1, false));
            }
        }
    }
}

#[test]
fn persistence_uses_ticks_and_survives_errors_but_resets_and_resizes_safely() {
    for p in [0, 1, 3] {
        let (mut circuit, display, pin) = fixture(p);
        let mut s = Simulator::default();
        s.synchronize(&circuit);
        settle(&mut s);
        s.set_input(pin, 1);
        settle(&mut s);
        for _ in 0..5 {
            s.tick();
            settle(&mut s);
        }
        s.set_enabled(false);
        s.set_input(pin, 0);
        assert!(s.pending_count() > 0);
        assert_eq!(s.matrix_cells(display), Some(vec![Bit::One]));
        s.settle().unwrap();
        assert_eq!(
            s.matrix_cells(display),
            Some(vec![if p > 0 { Bit::One } else { Bit::Zero }])
        );
        s.set_enabled(true);
        for _ in 0..10 {
            settle(&mut s);
        }
        if p > 0 {
            s.external_input(pin, Value::filled(1, Bit::Unknown));
            settle(&mut s);
            assert_eq!(s.matrix_cells(display), Some(vec![Bit::Unknown]));
            s.set_input(pin, 0);
            settle(&mut s);
            assert_eq!(s.matrix_cells(display), Some(vec![Bit::One]));
            circuit.components[0].io.on_color = [1, 2, 3, 128];
            assert!(!s.synchronize(&circuit));
            for tick in 1..=p {
                assert!(s.tick());
                settle(&mut s);
                assert_eq!(
                    s.matrix_cells(display),
                    Some(vec![if tick < p { Bit::One } else { Bit::Zero }])
                );
            }
        }
        s.set_input(pin, 1);
        settle(&mut s);
        s.set_input(pin, 0);
        settle(&mut s);
        s.reset();
        settle(&mut s);
        assert_eq!(s.matrix_cells(display), Some(vec![Bit::Zero]));
        circuit.components[0].io.matrix_rows = 32;
        assert!(s.synchronize(&circuit));
        settle(&mut s);
        assert_eq!(s.matrix_cells(display).unwrap().len(), 32);
    }
}
#[test]
fn persistence_is_independent_in_nested_instances_and_cached_roots() {
    let mut project = Project::default();
    let root = project.main;
    let cell = project.add("cell".into()).unwrap();
    let (mut c, display, pin) = fixture(3);
    c.components.iter_mut().find(|c| c.id == pin).unwrap().kind = Kind::Button;
    project.circuit_mut(cell).unwrap().circuit = c;
    let mut ids = vec![];
    for x in [200, 400] {
        let instance = project.instance(cell, Point::new(x, 100)).unwrap();
        ids.push(
            project
                .circuit_mut(root)
                .unwrap()
                .circuit
                .add_component(instance),
        );
    }
    let mut s = ProjectSimulator::default();
    s.synchronize(&project, root);
    s.settle().unwrap();
    s.set_button(&[ids[0]], pin, true);
    s.settle().unwrap();
    s.set_button(&[ids[0]], pin, false);
    s.settle().unwrap();
    assert_eq!(
        s.view(&[ids[0]]).unwrap().matrix_cells(display),
        Some(vec![Bit::One])
    );
    assert_eq!(
        s.view(&[ids[1]]).unwrap().matrix_cells(display),
        Some(vec![Bit::Zero])
    );
    s.tick();
    s.settle().unwrap();
    s.synchronize(&project, cell);
    s.settle().unwrap();
    assert_eq!(
        s.view(&[]).unwrap().matrix_cells(display),
        Some(vec![Bit::Zero])
    );
    s.synchronize(&project, root);
    s.settle().unwrap();
    for _ in 0..2 {
        s.tick();
        s.settle().unwrap();
    }
    assert_eq!(
        s.view(&[ids[0]]).unwrap().matrix_cells(display),
        Some(vec![Bit::Zero])
    );
}
