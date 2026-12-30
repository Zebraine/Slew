use crate::*;

fn valid(kind: Kind, edit: impl FnOnce(&mut Component)) -> bool {
    let mut c = Component::new(kind, Point::ZERO);
    edit(&mut c);
    let mut p = Project::default();
    p.main_circuit_mut().circuit.add_component(c);
    p.validate().is_ok()
}

#[test]
fn project_validates_native_properties_even_outside_the_codec() {
    for width in [0, 1, 2, 32, 33, u8::MAX] {
        for kind in [
            Kind::BitSlice,
            Kind::ReductionGate,
            Kind::Breakpoint,
            Kind::LedBar,
        ] {
            let min = if kind == Kind::LedBar { 2 } else { 1 };
            assert_eq!(valid(kind, |c| c.bits = width), (min..=32).contains(&width));
        }
        assert_eq!(
            valid(Kind::BitSlice, |c| c.input_bits = width),
            (8..=32).contains(&width)
        );
    }
    for offset in [0, 24, 25, 31, 32, u8::MAX] {
        assert_eq!(
            valid(Kind::BitSlice, |c| c.bit_slice.lsb = offset),
            offset <= 24
        );
    }
    for ticks in [0, 1, 65_535, 65_536, u32::MAX] {
        assert_eq!(
            valid(Kind::ResetPulse, |c| c.reset_pulse.ticks = ticks),
            (1..=65_535).contains(&ticks)
        );
    }
    for digits in [0, 1, 8, 9, u8::MAX] {
        assert_eq!(
            valid(Kind::HexDisplay, |c| c.io.hex_digits = digits),
            (1..=8).contains(&digits)
        );
    }
    assert!(!valid(Kind::Pin, |c| c.callout.dy = 1));
    assert!(!valid(Kind::Led, |c| c.io.hex_show_dp = false));
}

#[test]
fn callouts_check_both_endpoints_and_signed_offsets_without_overflow() {
    for (x, dx, ok) in [
        (0, 0, false),
        (0, i32::MIN, false),
        (0, 10_001, false),
        (-1_000_001, 1, false),
        (990_000, 10_000, true),
        (-990_000, -10_000, true),
        (990_001, 10_000, false),
        (-990_001, -10_000, false),
    ] {
        for vertical in [true, false] {
            assert_eq!(
                valid(Kind::Callout, |c| {
                    c.position = if vertical {
                        Point::new(0, x)
                    } else {
                        Point::new(x, 0)
                    };
                    (c.callout.dx, c.callout.dy) = if vertical { (0, dx) } else { (dx, 0) };
                    if (1..=10_000).contains(&dx.unsigned_abs()) {
                        assert!(c.callout.valid_at(c.callout.clamp_position(c.position)));
                    }
                }),
                ok
            );
        }
    }
}
