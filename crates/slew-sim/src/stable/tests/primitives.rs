use super::support::*;
use crate::{
    Bit, ProjectSimulator, Simulator, Value, analysis,
    combinational::{CombinationalModel, check_equivalence},
};
use slew_core::{Circuit, Component, Kind, Point, Project, ReductionOp, generation::Cell};

fn pin(c: &mut Circuit, at: Point, width: u8, output: bool) -> u64 {
    let mut pin = Component::new(Kind::Pin, at);
    pin.bits = width;
    pin.output = output;
    c.add_component(pin)
}

#[test]
fn slice_extracts_each_plane_and_recompiles_offsets() {
    use Bit::*;
    let mut c = Circuit::default();
    let mut slice = Component::new(Kind::BitSlice, Point::ZERO);
    slice.bit_slice.lsb = 28;
    slice.bits = 4;
    let input = pin(&mut c, slice.ports()[0], 32, false);
    let output = pin(&mut c, Point::ZERO, 4, true);
    slice.id = c.add_component(slice.clone());
    let mut sim = Simulator::default();
    sim.synchronize(&c);
    let value = Value::from_bits(std::iter::repeat_n(One, 28).chain([Unknown, Error, Zero, One]));
    sim.set_input_value(input, value);
    let report = sim.settle().unwrap();
    assert_eq!(report.compiled_nodes, 1);
    let expected = Value::from_bits([Unknown, Error, Zero, One].into_iter());
    assert_eq!(sim.drive_value(slice.id, 1), Some(expected));
    assert_eq!(sim.drive_value(slice.id, 0), None);
    assert_eq!(sim.port_value(output, 0), Some(expected));
    let p = Project::single("slice", c.clone());
    let model = CombinationalModel::compile(&p, p.main).unwrap();
    assert_eq!(
        model.evaluator().eval_batch(&[&[value]], 1),
        [vec![expected]]
    );
    slice.bit_slice.lsb = 0;
    c.replace_component(slice);
    assert!(sim.synchronize(&c));
    sim.settle().unwrap();
    assert_eq!(sim.port_value(output, 0), Some(Value::known(4, 15)));
}

fn reduced(op: ReductionOp, value: Value) -> Bit {
    use Bit::*;
    use ReductionOp::*;
    let base = match op {
        And | Nand if value.contains(Zero) => Zero,
        Or | Nor if value.contains(One) => One,
        _ if value.contains(Error) || value.contains(Unknown) => Error,
        And | Nand => One,
        Or | Nor => Zero,
        Xor | Xnor if value.number().unwrap().count_ones() % 2 == 1 => One,
        _ => Zero,
    };
    match (op, base) {
        (Nor | Nand | Xnor, One) => Zero,
        (Nor | Nand | Xnor, Zero) => One,
        _ => base,
    }
}

#[test]
fn reductions_cover_all_widths_and_all_three_bit_four_state_vectors() {
    use Bit::*;
    use ReductionOp::*;
    let states = [Zero, One, Unknown, Error];
    for width in 1..=32 {
        let column: Vec<_> = match width {
            1 => states.map(|b| Value::filled(1, b)).to_vec(),
            3 => (0..64usize)
                .map(|lane| Value::from_bits((0..3).map(|i| states[(lane >> (2 * i)) & 3])))
                .collect(),
            _ => vec![
                Value::known(width, 0),
                Value::known(width, u32::MAX),
                Value::known(width, 1 << (width - 1)),
                Value::known(width, (1 << (width - 1)) | 3),
                Value::filled(width, Error),
                Value::filled(width, Unknown),
            ],
        };
        let mut sim = Simulator::default();
        let mut c = Circuit::default();
        let mut gate = Component::new(Kind::ReductionGate, Point::ZERO);
        gate.bits = width;
        let input = pin(&mut c, gate.ports()[0], width, false);
        let output = pin(&mut c, Point::ZERO, 1, true);
        gate.id = c.add_component(gate.clone());
        for op in [And, Nand, Or, Nor, Xor, Xnor] {
            gate.reduction.op = op;
            c.replace_component(gate.clone());
            assert!(sim.synchronize(&c));
            let p = Project::single("reduce", c.clone());
            let model = CombinationalModel::compile(&p, p.main).unwrap();
            let rows = model.evaluator().eval_batch(&[&column], column.len());
            for (&value, row) in column.iter().zip(rows) {
                sim.set_input_value(input, value);
                sim.settle().unwrap();
                let expected = Value::filled(1, reduced(op, value));
                assert_eq!(
                    sim.port_value(output, 0),
                    Some(expected),
                    "{op:?} {}",
                    value.binary()
                );
                assert_eq!(row, [expected], "{op:?} {}", value.binary());
            }
        }
    }
}

#[test]
fn odd_inversion_through_a_slice_never_reports_a_settled_breakpoint() {
    let mut c = Circuit::default();
    let mut slice = Component::new(Kind::BitSlice, Point::ZERO);
    slice.bits = 1;
    slice.input_bits = 1;
    let slice = c.add_component(slice);
    let mut inverter = Component::new(Kind::ReductionGate, Point::new(100, 0));
    inverter.bits = 1;
    inverter.reduction.op = ReductionOp::Nand;
    let inverter = c.add_component(inverter);
    link(&mut c, (slice, 1), (inverter, 0));
    link(&mut c, (inverter, 1), (slice, 0));
    let bp = add(&mut c, Kind::Breakpoint, 1);
    let high = add(&mut c, Kind::Power, 1);
    link(&mut c, (high, 0), (bp, 0));
    let mut sim = Simulator::default();
    sim.synchronize(&c);
    assert_eq!(
        sim.settle().unwrap_err().reason,
        crate::stable::Failure::PropagationLimit
    );
    assert!(sim.breakpoint_hits().is_empty());
}

#[test]
fn mismatched_inputs_use_declared_width_and_drive_only_port_one() {
    for kind in [Kind::BitSlice, Kind::ReductionGate] {
        let mut c = Circuit::default();
        let part = Component::new(kind, Point::ZERO);
        pin(&mut c, part.ports()[0], 1, false);
        let id = c.add_component(part);
        let mut sim = Simulator::default();
        sim.synchronize(&c);
        sim.settle().unwrap();
        assert!(sim.port_mismatch(id, 0));
        assert_eq!(sim.drive_value(id, 0), None);
        assert_eq!(
            sim.drive_value(id, 1),
            Some(if kind == Kind::BitSlice {
                Value::filled(8, Bit::Unknown)
            } else {
                Value::filled(1, Bit::Error)
            })
        );
    }
}

#[test]
fn slice_and_reduction_inline_with_callout_and_prove_equivalent_to_a_wire() {
    let mut p = Project::default();
    let root = p.main;
    let child = p.add("bus".into()).unwrap();
    let c = &mut p.circuit_mut(child).unwrap().circuit;
    let mut slice = Component::new(Kind::BitSlice, Point::ZERO);
    slice.bits = 1;
    slice.input_bits = 1;
    let input = pin(c, slice.ports()[0], 1, false);
    let slice_id = c.add_component(slice);
    let gate = add(c, Kind::ReductionGate, 1);
    link(c, (slice_id, 1), (gate, 0));
    let output = output_pin(c);
    link(c, (gate, 1), (output, 0));
    let note = c.add_component(Component::new(Kind::Callout, Point::ZERO));
    let (inst, ports) = instance(&mut p, child, root, Point::new(400, 500));
    let index = |id| ports.iter().find(|p| p.0 == id).unwrap().1;
    let c = &mut p.main_circuit_mut().circuit;
    let pin_in = driven(c, (inst, index(input)));
    let pin_out = output_pin(c);
    link(c, (inst, index(output)), (pin_out, 0));
    let mut sim = ProjectSimulator::default();
    sim.synchronize(&p, root);
    for bit in [0, 1, 0] {
        sim.set_input(pin_in, bit);
        let report = sim.settle().unwrap();
        assert_eq!(report.inlined_instances, 1);
        assert_eq!(
            sim.view(&[inst]).unwrap().port_value(gate, 1),
            Some(Value::known(1, bit))
        );
        assert_eq!(
            sim.view(&[]).unwrap().port_value(pin_out, 0),
            Some(Value::known(1, bit))
        );
        assert!(sim.diagnostics(&[]).is_empty());
    }
    let truth = analysis::analyze(&p, root).unwrap();
    assert_eq!(truth.outputs()[0].values(), [Cell::Zero, Cell::One]);
    let model = CombinationalModel::compile(&p, root).unwrap();
    let mut wire = Project::default();
    let c = &mut wire.main_circuit_mut().circuit;
    pin(c, Point::ZERO, 1, false);
    pin(c, Point::ZERO, 1, true);
    let reference = CombinationalModel::compile(&wire, wire.main).unwrap();
    let column = [Value::known(1, 0), Value::known(1, 1)];
    assert!(
        check_equivalence(
            &mut model.evaluator(),
            &mut reference.evaluator(),
            &[&column],
            2,
            &[0],
            &[0]
        )
        .is_none()
    );
    p.circuit_mut(child).unwrap().circuit.remove(&[note].into());
    assert!(!sim.synchronize(&p, root));
    assert_eq!(
        analysis::analyze(&p, root).unwrap().outputs()[0].values(),
        truth.outputs()[0].values()
    );
}

#[test]
fn passive_bus_displays_observe_full_width_nibbles_and_optional_dot_order() {
    let mut sim = Simulator::default();
    for (digits, dp) in [(1, true), (1, false), (2, false), (8, false), (8, true)] {
        let mut c = Circuit::default();
        let mut hex = Component::new(Kind::HexDisplay, Point::ZERO);
        hex.io.hex_digits = digits;
        hex.io.hex_show_dp = dp;
        let id = c.add_component(hex);
        let input = pin(&mut c, Point::ZERO, 4 * digits, false);
        let mut bar = Component::new(Kind::LedBar, Point::ZERO);
        bar.bits = 4 * digits;
        let bar_id = c.add_component(bar.clone());
        let dots = dp.then(|| pin(&mut c, Point::new(10, 0), digits, false));
        sim.synchronize(&c);
        let number = 0x1802_341f;
        sim.set_input(input, number);
        if let Some(dot) = dots {
            sim.set_input(dot, 1 << (digits - 1));
        }
        sim.settle().unwrap();
        assert_eq!(
            sim.port_value(id, 0),
            Some(Value::known(4 * digits, number))
        );
        assert_eq!(
            sim.port_value(id, 1),
            dp.then(|| Value::known(digits, 1 << (digits - 1)))
        );
        assert_eq!(sim.port_value(bar_id, 0), sim.port_value(id, 0));
        assert_eq!(sim.drive_value(bar_id, 0), None);
        assert_eq!(sim.drive_value(id, 0), None);
        let lights = sim.led_bar_lights(bar_id).unwrap();
        assert_eq!(lights.len(), usize::from(digits) * 4);
        assert_eq!(lights[0], number & (1 << (4 * digits - 1)) != 0);
        assert!(*lights.last().unwrap());
        let glyphs = sim.hex_indicators(id).unwrap();
        assert_eq!(glyphs.len(), usize::from(digits));
        assert_eq!(sim.indicator(id), Some(glyphs[0]));
        for (i, glyph) in glyphs.iter().enumerate() {
            assert_eq!(glyph[7], dp && i == 0);
        }
        if digits == 8 {
            assert_eq!(
                glyphs[0][..7],
                [false, false, false, true, false, false, true]
            );
            assert!(glyphs[1][..7].iter().all(|b| *b));
            assert_eq!(
                glyphs[7][..7],
                [true, true, true, false, true, false, false]
            );
        }
        bar.id = bar_id;
        bar.io.active_high = false;
        bar.led_bar.bit_order = slew_core::LedBarOrder::LsbFirst;
        c.replace_component(bar);
        assert!(!sim.synchronize(&c));
        assert!(!sim.led_bar_lights(bar_id).unwrap()[0]);
        assert!(sim.diagnostics().is_empty());
    }
}
