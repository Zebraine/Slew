use super::super::*;
use crate::{Gate, Kind};

#[test]
fn table_form_selects_both_the_cached_cover_and_its_gates() {
    let mut a = Analysis::default();
    a.add_input("A".into()).unwrap();
    a.add_input("B".into()).unwrap();
    a.add_output("Y".into()).unwrap();
    for row in 0..4 {
        a.set_cell(0, row, Cell::from(matches!(row, 1 | 2)))
            .unwrap();
    }
    let mut cache = Minimizer::default();
    for (form, root) in [
        (Form::default(), Gate::Or),
        (Form::ProductOfSums, Gate::And),
        (Form::SumOfProducts, Gate::Or),
    ] {
        let options = GenerationOptions {
            form,
            ..Default::default()
        };
        let (c, resolved) = cache
            .generate_with_expressions(&a, options, || false)
            .unwrap();
        assert_eq!(resolved.expression(0), a.minimized(0, form));
        assert_eq!(c, a.generate_with_options(options).unwrap());
        let last = c
            .components
            .iter()
            .rfind(|p| matches!(p.kind, Kind::Gate(_)))
            .unwrap();
        assert_eq!(last.kind, Kind::Gate(root));
    }
}

fn chain(count: usize, operator: &str) -> Analysis {
    let mut a = Analysis::expressions();
    for i in 0..count {
        a.add_input(format!("I{i}")).unwrap();
    }
    a.add_output("Y".into()).unwrap();
    a.apply_expression(0, &a.inputs().join(operator)).unwrap();
    a
}

#[test]
fn multi_input_gates_compact_runs_and_keep_fanin_bounded() {
    for count in 2..=32 {
        for (operator, gate) in [(" & ", Gate::And), (" | ", Gate::Or), (" ^ ", Gate::Xor)] {
            let a = chain(count, operator);
            let original = a.clone();
            for basis in [GateBasis::Standard, GateBasis::Nand] {
                let c = a
                    .generate_with_options(GenerationOptions {
                        basis,
                        two_input_only: false,
                        ..GenerationOptions::default()
                    })
                    .unwrap();
                let gates: Vec<_> = c
                    .components
                    .iter()
                    .filter(|c| matches!(c.kind, Kind::Gate(_)))
                    .collect();
                assert!(
                    gates
                        .iter()
                        .all(|c| (2..=Gate::MAX_INPUTS).contains(&c.input_count()))
                );
                assert!(c.dangling_ends().is_empty());
                if basis == GateBasis::Standard {
                    assert!(gates.iter().all(|c| c.kind == Kind::Gate(gate)));
                    assert!(gates.iter().all(|c| gate != Gate::Xor
                        || c.input_count() == 2
                        || c.gate_options.xor_odd));
                    let levels = if count <= 8 { 1 } else { 2 };
                    let output = c.components.iter().find(|c| c.label == "Y").unwrap();
                    assert_eq!(
                        output.position.x,
                        300 + count as i32 * 30 + levels * 140 + 100
                    );
                    if count <= 8 {
                        assert_eq!(gates.len(), 1);
                        assert_eq!(gates[0].input_count(), count as u8);
                    } else if count == 32 {
                        assert_eq!(gates.len(), 5);
                    }
                } else {
                    assert!(gates.iter().all(|c| c.kind == Kind::Gate(Gate::Nand)));
                    if count <= 8 {
                        assert_eq!(
                            gates.len(),
                            match gate {
                                Gate::And => 2,
                                Gate::Or => count + 1,
                                _ => 4 * (count - 1),
                            }
                        );
                    }
                }
                assert_eq!(a, original);
                assert_eq!(
                    a.generate_with_options(GenerationOptions {
                        basis,
                        two_input_only: true,
                        ..GenerationOptions::default()
                    })
                    .unwrap(),
                    a.generate_with_basis(basis).unwrap()
                );
            }
        }
    }
}

#[test]
fn multi_input_cancellation_and_size_failure_leave_the_analysis_intact() {
    let mut a = chain(1, " | ");
    let mut text = "I0".to_owned();
    for _ in 0..9 {
        text = format!("({text}) | ({text})");
    }
    a.apply_expression(0, &text).unwrap();
    let original = a.clone();
    let options = GenerationOptions::default();
    assert!(a.generate_cancellable(options, || true).is_err());
    assert!(
        a.generate_with_options(GenerationOptions {
            basis: GateBasis::Nand,
            ..options
        })
        .is_err()
    );
    let compact = GenerationOptions {
        style: SynthesisStyle::Compact,
        basis: GateBasis::Nand,
        ..options
    };
    // The OR tree fits now that its 512 leaves share one complemented input.
    let (c, _, stats) = Minimizer::default()
        .generate_with_stats(&a, compact, || false)
        .unwrap();
    assert_eq!(stats.shared_inverters, 1);
    assert!(c.components.len() + c.wires.len() <= MAX_GENERATED_ITEMS);
    assert!(c.layout_diagnostics().dangling_wire_ends.is_empty());
    // A binary XOR tree still needs four NAND gates per internal node.
    let mut oversized = a.clone();
    oversized
        .apply_expression(0, &text.replace('|', "^"))
        .unwrap();
    let before = oversized.clone();
    assert!(oversized.generate_with_options(compact).is_err());
    assert_eq!(oversized, before);
    assert!(a.generate_with_options(options).is_ok());
    assert_eq!(a, original);
}

#[test]
fn compact_fan_in_and_nand_expansion_keep_clear_channels() {
    let mut a = chain(8, " ^ ");
    a.add_output("Z".into()).unwrap();
    a.apply_expression(1, "!I0 & !I1 & !I2 & !I3 & I4 & I5 & I6 & I7")
        .unwrap();
    for basis in [GateBasis::Standard, GateBasis::Nand] {
        for two_input_only in [true, false] {
            let c = a
                .generate_with_options(GenerationOptions {
                    basis,
                    two_input_only,
                    style: SynthesisStyle::Compact,
                    ..Default::default()
                })
                .unwrap();
            let layout = c.layout_diagnostics();
            assert!(
                layout.overlapping_components.is_empty(),
                "{basis:?} {:?}",
                layout.overlapping_components
            );
            assert!(
                layout.wire_body_collisions.is_empty(),
                "{basis:?} {:?}",
                layout.wire_body_collisions
            );
            assert!(
                layout.boundary_hugging_wires.is_empty(),
                "{basis:?} {:?}",
                layout.boundary_hugging_wires
            );
            assert!(layout.dangling_wire_ends.is_empty());
        }
    }
}
