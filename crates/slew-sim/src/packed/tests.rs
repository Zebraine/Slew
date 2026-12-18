use super::*;

#[test]
fn canonical_planes_roundtrip_and_identify_exact_changed_bits() {
    assert_eq!(size_of::<Packed>(), 16);
    let states = [Bit::Zero, Bit::One, Bit::Unknown, Bit::Error];
    for width in 0..=32 {
        let v = Value::from_bits((0..width).map(|i| states[i as usize % 4]));
        let p = Packed::from(v);
        assert_eq!(Value::from(p), v);
        assert_eq!((p.val | p.unk | p.err) & !mask(width), 0);
        assert_eq!((p.val & p.unk) | (p.unk & p.err) | (p.val & p.err), 0);
        for i in 0..width {
            for next in states {
                let other =
                    Value::from_bits((0..width).map(|j| if i == j { next } else { v.bit(j) }));
                assert_eq!(
                    p.difference(other.into()),
                    if v.bit(i) == next { 0 } else { 1 << i }
                );
            }
            assert_eq!(
                Value::from(p.slice(i, width - i)),
                Value::from_bits((i..width).map(|j| v.bit(j)))
            );
        }
    }
}
