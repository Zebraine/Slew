//! Opt-in mapped window checks. Events are local to this Rune runtime.
#![forbid(unsafe_code)]
use super::{
    chrome::{click, present},
    *,
};
use slew_app::inspector::{Form, Row};
use slew_core::generation::Analysis;
use slew_editor::{ColorScheme, Density, UiScale, shortcuts::Command};

fn reveal(rt: &mut Runtime<State>, scope: &str, key: &str) {
    rt.update(|_, tx| tx.scroll_center_in_instant(scope, key));
}
fn slot(rt: &Runtime<State>, name: &str) -> usize {
    Form::build(&rt.state.m)
        .rows
        .into_iter()
        .find_map(|r| match r {
            Row::Field(i, label, _) if label == name => Some(i),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {name}"))
}
fn adjust(rt: &mut Runtime<State>, id: &str, fraction: f32) {
    let ([x, y, w, h], _) = rt.presented(id).unwrap();
    rt.pointer_down(x + 7., y + h / 2.);
    rt.pointer_move(x + 6. + fraction * (w - 12.), y + h / 2.);
    rt.pointer_up(x + 6. + fraction * (w - 12.), y + h / 2.);
}
impl Live {
    pub(super) fn dialog_delay(&self) -> Duration {
        Duration::from_millis(if matches!(self.step, 4 | 8 | 16 | 23 | 29 | 31) {
            1100
        } else {
            110
        })
    }
    pub(super) fn dialogs(&mut self, rt: &mut Runtime<State>) -> bool {
        let act = |rt: &mut Runtime<State>, a| rt.state.act(a, [0.; 2]);
        match self.step {
            0 => click(rt, "settings"),
            1 => click(rt, "category2"),
            2 => click(rt, "dark"),
            3 => {
                click(rt, "schemeNord");
                eprintln!("capture settings");
            }
            4 => {
                assert_eq!(rt.state.m.settings.color_scheme, ColorScheme::Nord);
                reveal(rt, "settingsList", "pick-accent")
            }
            5 => click(rt, "pick-accent"),
            6 => reveal(rt, "settingsList", "accent-0"),
            7 => {
                adjust(rt, "accent-0", 0.7);
                eprintln!("capture colors");
            }
            8 => {
                assert!(rt.state.m.settings.custom_colors.dark.accent.is_some());
                reveal(rt, "settingsList", "density1")
            }
            9 => click(rt, "density1"),
            10 => reveal(rt, "settingsList", "scale110"),
            11 => click(rt, "scale110"),
            12 => {
                assert_eq!(rt.state.m.settings.ui_scale, UiScale::P110);
                assert_eq!(rt.state.m.settings.density, Density::Compact);
                click(rt, "category4");
            }
            13 => click(rt, "record-file.save"),
            14 => key(rt, Key::Command('n')),
            15 => {
                present(rt, "swap");
                eprintln!("capture conflict");
            }
            16 => click(rt, "swap"),
            17 => {
                assert_eq!(
                    rt.state.m.settings.shortcuts.get(Command::Save),
                    Command::New.default_chord()
                );
                click(rt, "dismiss");
            }
            18 => act(rt, Action::Dialog(Dialog::Generator)),
            19 => {
                let mut a = Analysis::default();
                for i in 0..12 {
                    a.add_input(format!("A{i}")).unwrap();
                }
                for i in 0..6 {
                    a.add_output(format!("Q{i}")).unwrap();
                }
                rt.state.m.settings.truth_table = true;
                let g = &mut rt.state.panels.generator;
                g.analysis = a;
                g.show_truth_table = true;
                g.refresh();
                click(rt, "table");
            }
            20 => key(rt, Key::End),
            21 => key(rt, Key::PageUp),
            22 => {
                assert_eq!(rt.state.panels.grid.row, 4085);
                present(rt, "value4085-12");
                eprintln!("capture truth");
            }
            23 => key(rt, Key::Escape),
            24 => {
                act(
                    rt,
                    Action::Tool(Tool::Place(Kind::Gate(slew_core::Gate::And))),
                );
                rt.state.m.editor.template.gate_options.negated = 0x96;
            }
            25 => reveal(rt, "sidebar", &format!("slider{}", slot(rt, "Inputs"))),
            26 => adjust(rt, &format!("slider{}", slot(rt, "Inputs")), 1.),
            27 => reveal(rt, "sidebar", "msb"),
            28 => {
                assert_eq!(rt.state.m.editor.template.input_count(), 8);
                present(rt, "bit7");
                eprintln!("capture inspector");
            }
            29 => click(rt, &format!("choice{}", slot(rt, "Gate size"))),
            30 => {
                present(rt, "menuRow-0-0");
                eprintln!("capture choice");
            }
            31 => click(rt, "menuRow-0-0"),
            32 => act(rt, Action::Dialog(Dialog::ProjectOptions)),
            33 => key(rt, Key::Escape),
            34 => act(rt, Action::File(FileAction::ExportImage)),
            35 => {
                present(rt, "preview");
                key(rt, Key::Tab);
                let (x, y) = rt.find("preview").unwrap();
                rt.pointer_down(x, y);
                rt.pointer_move(x + 24., y - 14.);
                rt.pointer_up(x + 24., y - 14.);
                rt.wheel_event(rune::WheelEvent::new(0., 40.).at(x, y));
            }
            36 => {
                let Some(HostDialog::ExportPreview(v)) = &rt.state.panels.host else {
                    panic!("lost export dialog");
                };
                assert!(v.ready() && v.message().is_none());
                assert_ne!(
                    v.frame().unwrap().zoom(),
                    f64::from(rt.state.view.camera.zoom)
                );
                eprintln!("export preview pan and zoom passed");
                click(rt, "dismiss");
            }
            37 => {
                assert!(rt.state.panels.host.is_none());
                rt.state.m.settings.files.file_dialog = slew_editor::FileDialogMode::BuiltIn;
                act(rt, Action::File(FileAction::Open));
            }
            38 => {
                if !rt.state.panels.picker().is_some_and(|p| p.scanned) {
                    return false;
                }
                key(rt, Key::End);
            }
            39 => key(rt, Key::Escape),
            40 => act(rt, Action::File(FileAction::ManageLibraries)),
            41 => {
                present(rt, "projectList");
                click(rt, "browse");
            }
            42 => {
                present(rt, "librarySearch");
                key(rt, Key::Command('f'));
            }
            43 => key(rt, Key::Text("counter".into())),
            44 => {
                if rt.state.session.loading() {
                    return false;
                }
                present(rt, "browseList");
                present(rt, "install");
                assert!(
                    matches!(&rt.state.panels.host, Some(HostDialog::Libraries(m)) if m.query() == "counter")
                );
                // The counter fixture is its own project-neighbor library.
                // Exercise removal only for that unambiguous native match.
                if let Some(HostDialog::Libraries(m)) = &rt.state.panels.host
                    && let slew_app::dialogs::libraries::Page::Browse(rows) = &m.page
                    && let [i] = m.visible()
                    && Some(&rows[*i].path) == rt.state.doc.path.as_ref()
                    && rows[*i].error.is_none()
                    && rt.state.m.project().circuit_libraries.is_empty()
                {
                    click(rt, "add");
                } else {
                    click(rt, "clearLibrarySearch");
                    self.step = 50;
                }
            }
            45 => {
                assert!(rt.state.m.project().circuit_libraries.is_empty());
                click(rt, "confirm");
            }
            46 => {
                if rt.state.session.loading() {
                    return false;
                }
                assert_eq!(rt.state.m.project().circuit_libraries.len(), 1);
                click(rt, "projectLibraries");
            }
            47 => {
                if rt.state.session.loading() {
                    return false;
                }
                click(rt, "removeLibrary");
            }
            48 => {
                present(rt, "undoChange");
                present(rt, "discardChanges");
            }
            49 => {
                assert_eq!(rt.state.m.project().circuit_libraries.len(), 1);
                click(rt, "confirm");
            }
            50 => {
                if rt.state.session.loading() {
                    return false;
                }
                assert!(rt.state.m.project().circuit_libraries.is_empty());
                present(rt, "notice");
                click(rt, "clearLibrarySearch");
            }
            51 => {
                assert!(
                    matches!(&rt.state.panels.host, Some(HostDialog::Libraries(m)) if m.query().is_empty())
                );
                click(rt, "repositories");
            }
            52 => {
                if rt.state.session.loading() {
                    return false;
                }
                present(rt, "repositoryList");
                present(rt, "fetch");
                present(rt, "toggleRepository0");
            }
            53 => {
                assert!(
                    matches!(&rt.state.panels.host, Some(HostDialog::Libraries(m))
                        if m.reference().is_empty() && m.total() == 0 && m.busy.is_none()
                        && m.repositories.iter().all(|repo| !repo.expanded && !repo.busy))
                );
                present(rt, "repositoryRef");
                key(rt, Key::Escape);
            }
            54 => {
                assert!(rt.state.panels.host.is_none());
                if !rt.state.doc.dirty {
                    return self.complete(rt);
                }
                act(rt, Action::Command(Command::Undo));
            }
            55 => {
                if rt.state.session.loading() {
                    return false;
                }
                assert_eq!(rt.state.m.project().circuit_libraries.len(), 1);
                act(rt, Action::Command(Command::Undo));
                eprintln!("library removal and undo complete");
            }
            56 => {
                if rt.state.session.loading() {
                    return false;
                }
                assert!(rt.state.panels.host.is_none());
                return self.complete(rt);
            }
            _ => unreachable!(),
        }
        true
    }
}
