use super::*;

#[test]
fn rejects_overflow_and_tables_above_the_process_cap() {
    assert!(Estimate::default().array::<u64>(usize::MAX).is_none());
    let mut estimate = Estimate::default();
    estimate.array::<u8>(usize::MAX).unwrap();
    assert!(estimate.array::<u8>(1).is_none());
    assert!(Estimate(LIMIT + 1).reserve().is_none());
    let first = Estimate(1).reserve().unwrap();
    assert!(Estimate(LIMIT).reserve().is_none());
    drop(first);
    without_acceleration(|| assert!(Estimate(1).reserve().is_none()));
    assert!(Estimate(1).reserve().is_some());
}
