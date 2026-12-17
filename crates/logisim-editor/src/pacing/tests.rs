use super::*;
#[test]
fn rational_slots_skip_misses_and_respect_slower_displays() {
    let start = Instant::now();
    let hz120 = Cadence::default();
    assert_eq!(
        hz120.next(start, start + Duration::from_millis(999)),
        start + Duration::from_secs(1)
    );
    assert_eq!(
        hz120.next(start, start + Duration::from_secs(60)) - start,
        Duration::from_nanos(60_008_333_334)
    );
    let slow = Duration::from_nanos(16_683_350);
    for rate in [MaxFrameRate::Hz60, MaxFrameRate::Hz120, MaxFrameRate::Vsync] {
        assert_eq!(Cadence::new(rate, Some(slow)).period(), slow);
    }
    let fast = Duration::from_nanos(4_166_667);
    assert_eq!(Cadence::new(MaxFrameRate::Vsync, Some(fast)).period(), fast);
    assert_eq!(Cadence::new(MaxFrameRate::Hz120, Some(fast)), hz120);
    assert_eq!(
        Cadence::new(MaxFrameRate::Vsync, None),
        Cadence::new(MaxFrameRate::Hz60, None)
    );
}
