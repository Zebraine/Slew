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
    use slew_core::generation::Cell;
    let mut generator = Generator {
        section: Section::Expressions,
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
        assert!(!generator.stage.running());
        assert!(generator.take_request().is_none());
    }
    generator.analysis.rename(true, 0, "NewA".into()).unwrap();
    generator.refresh();
    assert!(!generator.stage.running());
    generator.analysis.set_cell(0, 0, Cell::Zero).unwrap();
    generator.refresh();
    assert!(generator.stage.running());
    finish_jobs(&mut generator);
    generator.analysis.set_cell(0, 0, Cell::DontCare).unwrap();
    generator.refresh();
    assert!(!generator.stage.running());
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

#[test]
fn editing_supersedes_simplification_and_lazy_cache_hits() {
    let mut a = Analysis::default();
    a.add_output("Y".into()).unwrap();
    let mut g = Generator::default();
    g.load_analysis(a);
    g.open = true;
    assert!(g.take_request().is_none());
    g.section = Section::Expressions;
    g.ensure_expression();
    let first = g.take_request().unwrap();
    g.edit_expression("new");
    g.ensure_expression();
    g.receive(first.serial, first.execute(|| false), true);
    assert_eq!(g.draft, "new");
    assert!(g.take_request().is_none());
    g.refresh();
    finish_jobs(&mut g);
    g.form = Form::ProductOfSums;
    g.request_simplify();
    let simplify = g.take_request().unwrap();
    g.edit_expression("1");
    g.request_minimize();
    g.receive(simplify.serial, simplify.execute(|| false), true);
    assert_eq!(g.draft, "1");
    assert_eq!(g.stage, Stage::Idle);
    assert!(g.take_request().is_none());
}
