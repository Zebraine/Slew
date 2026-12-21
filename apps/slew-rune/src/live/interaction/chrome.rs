//! Exercise the actual mapped Rune window. Hold each capture long enough
//! for an external compositor screenshot, without injecting desktop input.
use super::*;

fn point(rt: &mut Runtime<State>, name: &str) -> (f32, f32) {
    let (x, y) = rt.find(name).unwrap_or_else(|| panic!("missing {name}"));
    rt.pointer_move(x, y);
    (x, y)
}
pub(super) fn click(rt: &mut Runtime<State>, name: &str) {
    let (x, y) = point(rt, name);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
}
fn handle(rt: &mut Runtime<State>, name: &str, dx: f32, dy: f32) {
    let (x, y) = point(rt, name);
    rt.pointer_down(x, y);
    rt.pointer_move(x + dx, y + dy);
    rt.pointer_up(x + dx, y + dy);
}
pub(super) fn present(rt: &Runtime<State>, name: &str) {
    let ([x, y, w, h], _) = rt
        .presented(name)
        .unwrap_or_else(|| panic!("missing {name}"));
    let (width, height) = rt.viewport();
    assert!(
        w > 0. && h > 0. && x >= 0. && y >= 0. && x + w <= width + 0.1 && y + h <= height + 0.1,
        "{name} {x} {y} {w} {h}"
    );
}
impl Live {
    pub(super) fn chrome_delay(&self) -> Duration {
        Duration::from_millis(match self.step {
            1 | 5 | 12 | 17 => 1000,
            4 => 220,
            _ => 105,
        })
    }
    pub(super) fn chrome(&mut self, rt: &mut Runtime<State>) -> bool {
        let (width, height) = rt.viewport();
        let drop = (width - 115., height * 0.58);
        match self.step {
            0 => {
                for id in ["project", "inspector", "canvas", "tool0/symbol", "zoom3"] {
                    present(rt, id)
                }
                present(
                    rt,
                    &format!("circuit{}/symbol", rt.state.m.active_circuit()),
                );
                if width < 860. {
                    present(rt, "toolsMenu");
                }
                eprintln!("capture main {width}x{height}");
            }
            1 => click(rt, "menu0"),
            2 => {
                point(rt, "menu3");
            }
            3 => {
                assert_eq!(rt.state.bar_index(), Some(3));
                point(rt, "menuRow-0-5");
            }
            4 => {
                present(rt, "popup");
                present(rt, "popup1");
                eprintln!("capture nested");
            }
            5 => key(rt, Key::Escape),
            6 => {
                assert_eq!(rt.state.popup.as_ref().unwrap().levels.len(), 1);
                key(rt, Key::Escape);
            }
            7 => handle(rt, "columnSplitter", -56., 0.),
            8 => {
                assert!(rt.state.m.layout.sidebar_width < 320.);
                handle(rt, "rowSplitter", 0., -36.);
            }
            9 => {
                let layout = rt.state.m.layout;
                assert!(layout.split < slew_app::workspace::WorkspaceLayout::default().split);
                eprintln!(
                    "splitters width={} split={}",
                    layout.sidebar_width, layout.split
                );
                click(rt, "components");
            }
            10 => click(rt, "groupWiring"),
            11 => {
                present(rt, "kindPin/symbol");
                let (x, y) = point(rt, "kindPin");
                rt.pointer_down(x, y);
                rt.pointer_move(drop.0, drop.1);
                eprintln!("capture drag");
            }
            12 => {
                present(rt, "dragGhost");
                rt.pointer_up(drop.0, drop.1);
            }
            13 => {
                let session = &rt.state.m.editor.session;
                assert_eq!(
                    session
                        .circuit
                        .component(*session.selection.first().unwrap())
                        .unwrap()
                        .kind,
                    Kind::Pin
                );
                assert!(rt.state.doc.dirty);
                present(rt, "badge");
                eprintln!("catalogue drop selected pin");
                key(rt, Key::Command('z'));
            }
            14 => {
                assert!(!rt.state.doc.dirty);
                rt.state.m.settings.show_telemetry = true;
                bench::run(&mut rt.state);
            }
            15 => {
                if rt.state.m.editor.simulation.view.ticks == 0 {
                    return false;
                }
                point(rt, "status");
            }
            16 => {
                // Wait for a completed sampling interval, with the pointer at rest.
                let view = &rt.state.m.editor.simulation.view;
                if rt.presented("tip").is_none() || view.frames_per_second.is_none() {
                    return false;
                }
                present(rt, "tip");
                assert!(view.actual_tick_hz > 0.);
                self.ticks = view.ticks;
                eprintln!(
                    "capture tooltip ticks={} actual_hz={:.2}",
                    self.ticks, view.actual_tick_hz
                );
            }
            17 => {
                present(rt, "tip");
                let ticks = rt.state.m.editor.simulation.view.ticks;
                assert!(ticks > self.ticks);
                eprintln!("live status ticks={ticks}");
                return self.complete(rt);
            }
            _ => unreachable!(),
        }
        true
    }
}
