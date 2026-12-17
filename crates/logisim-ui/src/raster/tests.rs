use super::*;
#[test]
fn lru_enforces_both_caps_and_recycles_replacements() {
    let mut c = Cache::<_, _, 2, 7>::default();
    c.insert(1, 10, 2);
    c.insert(2, 20, 2);
    assert_eq!(*c.get(&1).unwrap(), 10);
    c.insert(3, 30, 3);
    assert!(c.get(&2).is_none());
    c.insert(1, 11, 5);
    assert!(c.get(&3).is_none());
    assert_eq!(*c.get(&1).unwrap(), 11);
    assert_eq!((c.bytes, c.slots.len()), (5, 2));
    c.insert(4, 40, 9);
    assert!(c.get(&4).is_none());
}
