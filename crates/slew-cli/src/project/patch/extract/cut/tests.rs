use super::*;
use slew_core::Component;

#[test]
fn w5_shared_driver_and_pull_records_charge_every_group_and_operation() {
    let mut c = Circuit::default();
    let source = c.add_component(Component::new(Kind::Constant, Point::ZERO));
    let pull = c.add_component(Component::new(Kind::PullResistor, Point::ZERO));
    let sink = c.add_component(Component::new(Kind::Led, Point::ZERO));
    let membership = BTreeMap::from([(source, 0), (pull, 0), (sink, 1)]);
    let graph = c.connectivity();
    let prepare = |remaining: &mut usize| {
        partition(
            &c,
            &graph,
            &membership,
            vec![Cut::default(), Cut::default()],
            remaining,
            true,
        )
    };
    let mut remaining = 7;
    let plan = prepare(&mut remaining).unwrap();
    for group in plan.cuts {
        let evidence = &group.boundaries[0].drivers;
        assert_eq!(evidence.len(), 2);
        assert!(
            evidence
                .iter()
                .any(|d| d["id"] == pull && d["pull"] == true)
        );
        assert!(
            evidence
                .iter()
                .any(|d| d["id"] == source && d["source_bit"] == 0)
        );
    }
    assert_eq!(remaining, 3);
    assert!(prepare(&mut remaining).is_err());
}
