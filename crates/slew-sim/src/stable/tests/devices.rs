use super::support::*;
use crate::{Bit, ProjectSimulator, Simulator, Value, stable::Failure};
use slew_core::{
    Circuit, CounterOverflow, FlipFlop, Kind, Latch, Plexer, PlexerRole, Point, Project, Trigger,
};

#[test]
fn interactive_sources_publish_on_edits_and_reset() {
    fn run(dense: bool) {
        let mut c = Circuit::default();
        let dip = add(&mut c, Kind::DipSwitch, 1);
        let stick = add(&mut c, Kind::Joystick, 5);
        let slider = add(&mut c, Kind::Slider, 4);
        let x = chain(&mut c, stick, 2);
        let out = chain(&mut c, slider, 1);
        let mut sim = Simulator::default();
        sim.synchronize(&c);
        sim.settle_compiled().unwrap();
        assert_eq!(sim.dense.is_some(), dense);
        assert_eq!(sim.port_value(x, 0), Some(Value::known(5, 16)));
        sim.set_input(dip, 5);
        sim.toggle_input(dip, 1);
        sim.set_joystick(stick, Point::new(-14, 14));
        sim.settle_compiled().unwrap();
        for i in 0..4 {
            assert_eq!(
                sim.port_value(dip, i),
                Some(Value::known(1, u32::from(i < 3)))
            );
        }
        assert_eq!(sim.port_value(x, 0), Some(Value::known(5, 1)));
        assert_eq!(sim.port_value(stick, 1), Some(Value::known(5, 31)));
        let mut edited = c.component(slider).unwrap().clone();
        edited.io.slider_value = 9;
        c.replace_component(edited);
        assert!(sim.synchronize(&c));
        sim.settle_compiled().unwrap();
        assert_eq!(sim.port_value(out, 0), Some(Value::known(4, 9)));
        assert_eq!(sim.port_value(x, 0), Some(Value::known(5, 1)));
        sim.reset();
        sim.settle_compiled().unwrap();
        assert_eq!(sim.port_value(out, 0), Some(Value::known(4, 9)));
        assert_eq!(sim.port_value(x, 0), Some(Value::known(5, 16)));
        assert_eq!(sim.port_value(dip, 0), Some(Value::known(1, 0)));
    }
    run(true);
    crate::budget::without_acceleration(|| run(false));
}

#[test]
fn terminals_sample_the_same_edge_and_restore_the_fifo_and_screen() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let keyboard = add(c, Kind::Keyboard, 7);
    let tty = add(c, Kind::Tty, 7);
    let data = chain(c, keyboard, 2);
    link(c, (data, 0), (tty, 0));
    let clock = driven(c, (keyboard, 2));
    link(c, (clock, 0), (tty, 1));
    let clear = driven(c, (keyboard, 4));
    link(c, (clear, 0), (tty, 3));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.settle_compiled().unwrap();
    assert_eq!(
        sim.view(&[]).unwrap().port_value(keyboard, 1),
        Some(Value::known(1, 0))
    );
    for ch in [65, 66] {
        sim.type_character(&[], keyboard, ch);
    }
    sim.settle_compiled().unwrap();
    assert_eq!(
        sim.view(&[]).unwrap().port_value(keyboard, 1),
        Some(Value::known(1, 1))
    );
    sim.set_input(clock, 1);
    sim.settle_compiled().unwrap();
    let check = |sim: &ProjectSimulator| {
        let view = sim.view(&[]).unwrap();
        assert_eq!(view.keyboard_buffer(keyboard).unwrap(), [66]);
        assert_eq!(view.port_value(data, 0), Some(Value::known(7, 66)));
        assert_eq!(view.tty(tty).unwrap().lines[0], [65]);
    };
    check(&sim);
    let saved = sim.checkpoint().unwrap();
    sim.set_input(clear, 1);
    sim.settle_compiled().unwrap();
    let view = sim.view(&[]).unwrap();
    assert!(view.tty(tty).unwrap().lines[0].is_empty());
    assert!(view.keyboard_buffer(keyboard).unwrap().is_empty());
    assert_eq!(view.port_value(keyboard, 1), Some(Value::known(1, 0)));
    sim.restore(&saved).unwrap();
    sim.settle_compiled().unwrap();
    check(&sim);
    for v in [0, 1] {
        sim.set_input(clock, v);
        sim.settle_compiled().unwrap();
    }
    assert_eq!(sim.view(&[]).unwrap().tty(tty).unwrap().lines[0], [65, 66]);
}

#[test]
fn matrix_persistence_starts_at_convergence_and_expires_on_ticks() {
    let mut c = Circuit::default();
    let matrix = add(&mut c, Kind::DotMatrix, 1);
    let io = &mut c.components[0].io;
    io.matrix_rows = 2;
    io.matrix_columns = 2;
    io.matrix_persistence = 2;
    let pin = driven(&mut c, (matrix, 0));
    let mut sim = Simulator::default();
    sim.synchronize(&c);
    for v in [2, 0] {
        sim.set_input(pin, v);
        sim.settle_compiled().unwrap();
    }
    for expected in [Bit::One, Bit::One, Bit::Zero] {
        assert_eq!(sim.matrix_cells(matrix).unwrap()[0], expected);
        assert!(sim.tick());
        sim.settle_compiled().unwrap();
    }
}

#[test]
fn decoder_holds_raw_segments_across_checkpoint_and_electrical_edits() {
    let mut p = Project::default();
    let c = &mut p.main_circuit_mut().circuit;
    let decoder = add(c, Kind::Plexer(Plexer::DisplayDecoder), 1);
    c.components[0].plexing.multibit = true;
    let logic = c.components[0].plexer_logic().unwrap();
    let data = driven(
        c,
        (decoder, logic.port_index(PlexerRole::Input(0)).unwrap()),
    );
    let en = driven(c, (decoder, logic.port_index(PlexerRole::Enable).unwrap()));
    let segments = |sim: &ProjectSimulator| {
        Value::from_bits((0..7).map(|i| {
            sim.view(&[])
                .unwrap()
                .drive_value(decoder, i)
                .unwrap()
                .bit(0)
        }))
        .binary()
    };
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, p.main);
    sim.set_input(data, 5);
    sim.set_input(en, 1);
    sim.settle_compiled().unwrap();
    assert_eq!(segments(&sim), "1101101");
    sim.set_input(en, 0);
    sim.set_input(data, 2);
    sim.settle_compiled().unwrap();
    assert_eq!(segments(&sim), "1101101");
    let saved = sim.checkpoint().unwrap();
    sim.set_input(en, 1);
    sim.settle_compiled().unwrap();
    assert_eq!(segments(&sim), "1011011");
    sim.restore(&saved).unwrap();
    add(&mut p.main_circuit_mut().circuit, Kind::Power, 1);
    sim.synchronize(&p, p.main);
    sim.settle_compiled().unwrap();
    assert_eq!(segments(&sim), "1101101");
    sim.reset();
    sim.settle_compiled().unwrap();
    assert_eq!(segments(&sim), "XXXXXXX");
}

#[test]
fn latches_and_flip_flops_toggle_when_closed_and_drive_both_outputs() {
    for kind in [
        Kind::Latch(Latch::D),
        Kind::Latch(Latch::Sr),
        Kind::FlipFlop(FlipFlop::D),
    ] {
        let mut c = Circuit::default();
        let id = add(&mut c, kind, 1);
        let en = driven(&mut c, (id, 2));
        let data = driven(&mut c, (id, 3));
        let reset = (kind == Kind::Latch(Latch::Sr)).then(|| driven(&mut c, (id, 4)));
        let mut sim = Simulator::default();
        sim.synchronize(&c);
        sim.settle_compiled().unwrap();
        assert!(sim.dense.is_some());
        sim.set_input(data, 1);
        sim.set_input(en, 1);
        sim.settle_compiled().unwrap();
        assert_eq!(stored(&sim, id), 1);
        sim.set_input(en, 0);
        sim.settle_compiled().unwrap();
        for v in [0, 1] {
            sim.toggle_stored(id);
            sim.settle_compiled().unwrap();
            assert_eq!(sim.port_value(id, 0), Some(Value::known(1, v)));
            assert_eq!(sim.port_value(id, 1), Some(Value::known(1, 1 - v)));
        }
        sim.set_input(data, 0);
        if let Some(r) = reset {
            sim.set_input(r, 1);
        }
        sim.set_input(en, 1);
        sim.settle_compiled().unwrap();
        assert_eq!(stored(&sim, id), 0);
    }
}

#[test]
fn level_triggered_storage_repeats_until_stable_or_limited() {
    for (trigger, active) in [(Trigger::High, 1), (Trigger::Low, 0)] {
        for kind in [
            Kind::FlipFlop(FlipFlop::D),
            Kind::Register,
            Kind::Counter,
            Kind::ShiftRegister,
            Kind::Random,
        ] {
            let mut c = Circuit::default();
            let id = add(
                &mut c,
                kind,
                if matches!(kind, Kind::FlipFlop(_) | Kind::Random) {
                    1
                } else {
                    4
                },
            );
            let config = &mut c.components[0].sequential;
            config.trigger = trigger;
            config.counter_max = 5;
            config.counter_overflow = CounterOverflow::Stay;
            config.random_seed = 17;
            let clk = driven(&mut c, (id, 2));
            let data = driven(
                &mut c,
                (
                    id,
                    if matches!(kind, Kind::FlipFlop(_)) {
                        3
                    } else {
                        1
                    },
                ),
            );
            let mode = (kind == Kind::ShiftRegister).then(|| driven(&mut c, (id, 3)));
            let mut sim = Simulator::default();
            sim.synchronize(&c);
            sim.set_input(clk, 1 - active);
            sim.settle_compiled().unwrap();
            sim.set_input(data, 1);
            if let Some(mode) = mode {
                sim.set_input(mode, 2);
            }
            sim.set_input(clk, active);
            if kind == Kind::Random {
                assert_eq!(
                    sim.settle_compiled().unwrap_err().reason,
                    Failure::PropagationLimit
                );
                assert!(sim.limited());
                continue;
            }
            sim.settle_compiled().unwrap();
            assert_eq!(
                stored(&sim, id),
                match kind {
                    Kind::Counter => 5,
                    Kind::ShiftRegister => 15,
                    _ => 1,
                }
            );
            assert_eq!(sim.settle_compiled().unwrap().sampled_components, 0);
        }
    }
}
