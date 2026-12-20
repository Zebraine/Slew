//! Opt-in window checks. Queue local Rune events after a presented frame so
//! each transition reaches the real window without global keyboard injection.
mod chrome;
mod dialogs;
use super::*;
use crate::state::Edit;
use rune::{Ime, Key, KeyEvent, Mods, Runtime};
use slew_app::workspace::{Dialog, LayoutTab, interaction::Modal};
use slew_core::Kind;
use slew_editor::project::CircuitCommand;

fn key(rt: &mut Runtime<State>, key: Key) {
    let mods = if matches!(key, Key::Command(_)) {
        Mods {
            cmd: true,
            ctrl: true,
            ..Mods::NONE
        }
    } else {
        Mods::NONE
    };
    let event = KeyEvent { key, mods };
    rt.key(event.clone());
    rt.key_up(event);
}

impl Live {
    pub(crate) fn after_frame(&mut self, rt: &mut Runtime<State>) {
        if !matches!(
            self.mode.as_str(),
            "audit" | "smoke" | "clipboard" | "chrome" | "dialogs"
        ) || rt.state.session.closed()
        {
            return;
        }
        if let Some(warnings) = rt.key_warnings() {
            assert!(
                warnings.is_empty(),
                "Rune identity diagnostics: {warnings:?}"
            );
        } else {
            rt.enable_key_warnings();
        }
        if self.step == 0 && !self.ready(&rt.state) {
            return;
        }
        // Let the window manager finish focusing the new text client before
        // sending composition events. An IME disable cancels pending preedit.
        let delay = if self.mode == "chrome" {
            self.chrome_delay()
        } else if self.mode == "dialogs" {
            self.dialog_delay()
        } else if self.step == 1 && self.mode != "audit" {
            if !rt.state.active || !rt.state.visible {
                return;
            }
            Duration::from_millis(600)
        } else {
            Duration::from_millis(85)
        };
        if self.step > 0
            && self
                .settled
                .is_some_and(|(start, _)| start.elapsed() < delay)
        {
            return;
        }
        let advance = match self.mode.as_str() {
            "chrome" => self.chrome(rt),
            "dialogs" => self.dialogs(rt),
            "audit" => self.audit(rt),
            _ => self.input(rt),
        };
        if !advance {
            return;
        }
        self.step += 1;
        self.settled = Some((Instant::now(), rt.state.frames));
        rt.invalidate();
    }

    fn input(&mut self, rt: &mut Runtime<State>) -> bool {
        let value = |rt: &mut Runtime<State>| {
            let edit = rt.state.edit.expect("active input");
            rt.state.fields.model(edit).unwrap().text.clone()
        };
        match self.step {
            0 => {
                let (x, y) = rt.find("prop0").unwrap();
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            }
            1 => {
                assert!(rt.ime_area().is_some());
                key(rt, Key::Command('a'));
                key(rt, Key::Text("AB".into()));
                key(rt, Key::Left);
            }
            2 => {
                assert_eq!(value(rt), "AB");
                rt.ime(Ime::Preedit("中".into(), Some((3, 3)), vec![]));
            }
            3 => {
                assert_eq!(rt.focused_preedit().map(|p| p.0), Some("中"));
                rt.ime(Ime::Preedit("中文".into(), Some((6, 6)), vec![]));
            }
            4 => {
                assert_eq!(rt.focused_preedit().map(|p| p.0), Some("中文"));
                rt.ime(Ime::Commit("中文".into()));
            }
            5 => {
                assert_eq!(value(rt), "A中文B");
                rt.ime(Ime::Preedit("拼".into(), None, vec![]));
            }
            6 => rt.ime(Ime::Preedit(String::new(), None, vec![])),
            7 => {
                assert_eq!(value(rt), "A中文B");
                assert!(rt.focused_preedit().is_none() && rt.ime_area().is_some());
                eprintln!("native input preedit, commit and cancel passed");
                key(rt, Key::Command('a'));
            }
            8 if self.mode == "smoke" => {
                let s = &mut rt.state;
                let field = s.fields.model(s.edit.unwrap()).unwrap();
                assert!(field.focused && field.selected() == "A中文B");
                eprintln!("smoke ready");
            }
            9 if self.mode == "smoke" => {
                if self.settled.unwrap().0.elapsed() < Duration::from_secs(2) {
                    return false;
                }
                key(rt, Key::Escape);
            }
            10 if self.mode == "smoke" => {
                rt.state.act(Action::Tool(Tool::Select), [0.; 2]);
            }
            11 if self.mode == "smoke" => {
                let slot = rt.effect_slot(crate::SLOT).unwrap();
                let s = &rt.state;
                let clock =
                    s.m.editor
                        .session
                        .circuit
                        .components
                        .iter()
                        .find(|c| c.kind == Kind::Clock)
                        .unwrap();
                let point = s.view.screen(clock.position);
                let [x, y, w, h] = slot.rect;
                let scale = slot.scale;
                let (width, height) = slew_render::cpu::dimensions(s.view.rect, scale);
                assert!((width as f32 - w).abs() <= 1. && (height as f32 - h).abs() <= 1.);
                let x = (x + (point.x - 10.) * scale).round() / scale;
                let y = (y + point.y * scale).round() / scale;
                eprintln!(
                    "smoke scale={scale} backing={width}x{height} slot={:?} clock=({x},{y})",
                    slot.rect
                );
                rt.pointer_move(x, y);
                rt.pointer_down(x, y);
                rt.pointer_up(x, y);
            }
            12 if self.mode == "smoke" => {
                let s = &rt.state;
                let clock =
                    s.m.editor
                        .session
                        .circuit
                        .components
                        .iter()
                        .find(|c| c.kind == Kind::Clock)
                        .unwrap();
                assert_eq!(
                    slew_app::inspector::Form::target(&s.m).unwrap().id,
                    clock.id
                );
                chrome::click(rt, "menu0");
            }
            13 if self.mode == "smoke" => {
                chrome::present(rt, "popup");
                eprintln!("clock hit and popup passed");
                key(rt, Key::Escape);
            }
            14 if self.mode == "smoke" => return self.complete(rt),
            // Run only on an isolated compositor with its own clipboard.
            8 => key(rt, Key::Command('x')),
            9 => {
                assert!(value(rt).is_empty());
                key(rt, Key::Command('v'));
            }
            10 => {
                if value(rt) != "A中文B" {
                    return false;
                }
                key(rt, Key::Escape);
            }
            11 => {
                let part = rt.state.m.editor.session.circuit.components[0].id;
                rt.state.act(Action::Issue([part].into()), [0.; 2]);
                key(rt, Key::Command('c'));
            }
            12 => {
                rt.update(|_, tx| {
                    tx.read_clipboard(|s: &mut State, content, _| {
                        let ok = content.text() == slew_editor::editor::CLIPBOARD_MARKER;
                        s.live.as_mut().unwrap().clipboard_ok = ok;
                    })
                });
            }
            _ if self.clipboard_ok => {
                eprintln!("field cut and paste, canvas marker copy and read passed");
                return self.complete(rt);
            }
            _ => return false,
        }
        true
    }

    fn audit(&mut self, rt: &mut Runtime<State>) -> bool {
        let s = &mut rt.state;
        let active = s.m.active_circuit();
        let action = match self.step {
            0 => {
                let other =
                    s.m.project()
                        .circuits
                        .iter()
                        .find(|c| c.id != active)
                        .unwrap()
                        .id;
                self.circuit = Some([active, other]);
                Action::Open(other, false)
            }
            1 => {
                let [first, other] = self.circuit.unwrap();
                assert_eq!(active, other);
                Action::Open(first, false)
            }
            2 => Action::Tab(LayoutTab::Components),
            3 => {
                s.begin(Edit::Catalogue, String::new());
                return true;
            }
            4 => {
                key(rt, Key::Text("gate".into()));
                return true;
            }
            5 => {
                assert_eq!(s.shell.nav.query(LayoutTab::Components), "gate");
                key(rt, Key::Escape);
                return true;
            }
            6 => Action::Issues,
            7 => {
                s.shell.issues = false;
                Action::Tab(LayoutTab::Circuits)
            }
            8 => Action::Tool(Tool::Place(Kind::Text)),
            9 => Action::Section(1),
            10 => Action::Section(1),
            11 => Action::Tool(Tool::Place(Kind::Rom)),
            12 => Action::Dialog(Dialog::Memory {
                placing: true,
                id: s.m.editor.template.id,
            }),
            13 => {
                assert!(rt.presented("word").is_some());
                rt.state.dismiss();
                return true;
            }
            14 => Action::Tool(Tool::Place(Kind::PlaRom)),
            15 => Action::Dialog(Dialog::Pla {
                placing: true,
                id: s.m.editor.template.id,
            }),
            16 => {
                assert!(rt.presented("matrix").is_some());
                rt.state.dismiss();
                return true;
            }
            17 => Action::Tool(Tool::Select),
            18 => Action::Mode(true),
            19 => Action::Mode(false),
            20 => Action::Dialog(Dialog::Settings),
            21 => {
                s.begin(Edit::Search, String::new());
                return true;
            }
            22 => {
                key(rt, Key::Text("color".into()));
                return true;
            }
            23 => {
                assert_eq!(s.panels.settings.query, "color");
                s.dismiss();
                return true;
            }
            24 => Action::Dialog(Dialog::Generator),
            26 => Action::Dialog(Dialog::Analysis(active)),
            28 => Action::Dialog(Dialog::ProjectOptions),
            30 => Action::Project(active, CircuitCommand::Add),
            32 => Action::Project(active, CircuitCommand::Rename),
            34 => Action::CustomRate,
            36 => Action::PickColor(0, vec![0, 0, 0, 255]),
            38 => Action::About,
            40 => {
                s.show(Modal::Error("Verification".into()));
                return true;
            }
            42 => Action::File(FileAction::Open),
            44 => Action::File(FileAction::ExportImage),
            46 => {
                s.present_host(HostDialog::Plugins(vec![]));
                return true;
            }
            48 => {
                s.present_host(HostDialog::Unsaved);
                return true;
            }
            50 => Action::Generate,
            52 => Action::Revert,
            54 => Action::Project(active, CircuitCommand::Remove),
            56 => Action::File(FileAction::SaveAs),
            58 => {
                s.present_host(HostDialog::Message {
                    title: "Notice".into(),
                    body: "Verification".into(),
                });
                return true;
            }
            60 => {
                s.present_host(HostDialog::Recovery(Default::default()));
                return true;
            }
            61 => {
                assert!(rt.a11y_json().contains("Recovery"));
                rt.state.panels.host = None;
                return true;
            }
            62 => return self.complete(rt),
            _ => {
                assert!(s.blocked());
                s.dismiss();
                return true;
            }
        };
        s.act(action, [0.; 2]);
        true
    }

    fn complete(&self, rt: &mut Runtime<State>) -> bool {
        eprintln!("{} complete, {} transitions", self.mode, self.step);
        assert!(!rt.state.doc.dirty);
        rt.state.sync(slew_app::Trigger::Close);
        assert!(rt.state.session.closed());
        false
    }
}
