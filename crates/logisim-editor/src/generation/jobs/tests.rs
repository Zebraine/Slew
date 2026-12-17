use super::*;

fn finish_jobs(generator: &mut Generator) {
    while let Some(request) = generator.take_request() {
        assert!(
            generator
                .receive(request.serial, request.execute(|| false), true)
                .is_none()
        );
    }
}

#[test]
fn cached_forms_survive_output_switches_rename_and_restore_but_not_table_changes() {
    use logisim_core::generation::Cell;
    let mut generator = Generator {
        analysis: Analysis::default(),
        ..Default::default()
    };
    generator.analysis.add_input("A".into()).unwrap();
    generator.analysis.add_input("B".into()).unwrap();
    generator.analysis.add_output("Y".into()).unwrap();
    generator.open = true;
    generator.analysis.set_cell(0, 3, Cell::One).unwrap();
    generator.refresh();
    finish_jobs(&mut generator);
    generator.form = Form::ProductOfSums;
    generator.request_simplify();
    finish_jobs(&mut generator);
    for form in [Form::SumOfProducts, Form::ProductOfSums] {
        assert!(
            generator
                .cache
                .cached(&generator.analysis, 0, form)
                .is_some()
        );
        generator.form = form;
        generator.request_simplify();
        assert!(!generator.computing);
        assert!(generator.take_request().is_none());
    }
    generator.analysis.rename(true, 0, "NewA".into()).unwrap();
    generator.refresh();
    assert!(!generator.computing);
    generator.analysis.set_cell(0, 0, Cell::Zero).unwrap();
    generator.refresh();
    assert!(generator.computing);
    finish_jobs(&mut generator);
    generator.analysis.set_cell(0, 0, Cell::DontCare).unwrap();
    generator.refresh();
    assert!(!generator.computing);
}

#[test]
fn superseded_build_cannot_install_or_complete_its_successor() {
    let mut generator = Generator {
        open: true,
        ..Default::default()
    };
    generator.request_build();
    let old = generator.take_request().unwrap();
    generator.name = "next".into();
    generator.request_build();
    let next = generator.take_request().unwrap();
    assert!(
        generator
            .receive(old.serial, old.execute(|| false), false)
            .is_none()
    );
    assert!(generator.generation_pending(next.serial));
    let build = generator
        .receive(next.serial, next.execute(|| false), false)
        .unwrap();
    assert!(matches!(build.destination, Destination::New(name) if name == "next"));
    assert!(!generator.generation_pending(next.serial));
}
