//! Responsive groups and controls in their presentation order.
use crate::{
    WorkspaceState,
    menus::{Item, Trigger, command_item, reset_chord},
    workspace::{Action, Zoom},
};
use slew_core::{Gate, Kind};
use slew_editor::{
    SimulationView, appearance, drawing::icons::Icon, editor::Tool, i18n::tr, shortcuts::Command,
    simulation::frequency, theme::Metrics,
};
use std::collections::BTreeSet;

#[derive(Debug, PartialEq)]
pub struct ToolbarLayout {
    pub wrapped: bool,
    pub overflow: bool,
    pub zoom: bool,
    pub fps: bool,
    pub rates: bool,
}
impl ToolbarLayout {
    pub fn compute(width: f32, art: bool) -> ToolbarLayout {
        // At comfortable density the two compact groups need 370 and
        // 460 logical pixels respectively (including rates and status).
        let wrapped = width < if art { 1096. } else { 860. };
        let overflow = width < if art { 580. } else { 1140. };
        ToolbarLayout {
            wrapped,
            overflow,
            zoom: width >= 390.,
            fps: width >= 1250.,
            rates: width >= 500.,
        }
    }
}
pub fn height(s: Metrics, width: f32, art: bool) -> f32 {
    if ToolbarLayout::compute(width, art).wrapped {
        s.toolbar_wrapped
    } else {
        s.toolbar_wide
    }
}
pub fn available(s: Metrics, width: f32, h: f32, art: bool) -> f32 {
    (h - s.menu - height(s, width, art) - s.zoom_bar - 5.).max(1.)
}

pub struct ArtToolbar {
    pub tools: Vec<Item>,
    pub snap: Item,
    pub circuit: Item,
    pub status: &'static str,
}
pub fn art_toolbar(m: &WorkspaceState, plan: &ToolbarLayout) -> ArtToolbar {
    use appearance::Tool::*;
    let a = &m.appearance;
    let mut tools = Vec::new();
    let mut more = Vec::new();
    for (i, t) in [
        Select, Text, Line, Curve, Polyline, Rect, Rounded, Ellipse, Polygon,
    ]
    .into_iter()
    .enumerate()
    {
        let item = Item::new(tr(t.name()), Action::Draw(t)).selected(t == a.tool);
        if plan.overflow && i >= 5 {
            more.push(item)
        } else {
            tools.push(item)
        }
    }
    if !more.is_empty() {
        let selected = more.iter().any(|it| it.checked);
        let name = if selected { tr(a.tool.name()) } else { "…" };
        tools.push(Item::new(name, Action::Menu(Trigger::Tools, more)).selected(selected))
    }
    ArtToolbar {
        tools,
        snap: Item::new(tr("Snap"), Action::Snap).selected(a.snap),
        circuit: Item::new(tr("Circuit layout"), Action::Mode(false)),
        status: tr(if m.editor.session.circuit.appearance.is_some() {
            "Custom appearance"
        } else {
            "Default appearance"
        }),
    }
}

pub fn undo(m: &WorkspaceState, mac: bool, art: bool) -> [(&'static str, Item); 2] {
    use Command::*;
    let [undo, redo] = if art {
        [AppearanceUndo, AppearanceRedo]
    } else {
        [Undo, Redo]
    };
    [
        ("↶", command_item(m, undo, mac)),
        ("↷", command_item(m, redo, mac)),
    ]
}
pub fn zoom_buttons(mac: bool) -> [(&'static str, Item); 4] {
    [
        ("−", "Zoom out", Zoom::Factor(1. / 1.1)),
        ("⌂", "Reset canvas", Zoom::Reset),
        ("+", "Zoom in", Zoom::Factor(1.1)),
        ("⊡", "Fit to canvas", Zoom::Fit),
    ]
    .map(|(symbol, label, z)| {
        let mut item = Item::new(tr(label), Action::Zoom(z));
        if z == Zoom::Reset {
            item.hint = reset_chord(mac).into()
        }
        (symbol, item)
    })
}
pub struct ToolButton {
    pub icon: Icon,
    pub item: Item,
    pub divider: bool,
}
pub struct CircuitToolbar {
    pub tools: Vec<ToolButton>,
    pub rotate: Item,
}
pub fn circuit_toolbar(m: &WorkspaceState, mac: bool, plan: &ToolbarLayout) -> CircuitToolbar {
    let mut tools = Vec::new();
    let selected = m.editor.tool;
    let mut more = vec![];
    let mut extra = None;
    for (i, (icon, t, cmd)) in [
        (Icon::Poke, Tool::Poke, Some(Command::ToolPoke)),
        (Icon::Select, Tool::Select, Some(Command::ToolSelect)),
        (Icon::Wire, Tool::Wire, Some(Command::ToolWire)),
        (Icon::Pin, Tool::Place(Kind::Pin), None),
        (Icon::Text, Tool::Place(Kind::Text), Some(Command::ToolText)),
        (
            Icon::Tunnel,
            Tool::Place(Kind::Tunnel),
            Some(Command::ToolTunnel),
        ),
        (Icon::Not, Tool::Place(Kind::Gate(Gate::Not)), None),
        (Icon::And, Tool::Place(Kind::Gate(Gate::And)), None),
        (Icon::Or, Tool::Place(Kind::Gate(Gate::Or)), None),
    ]
    .into_iter()
    .enumerate()
    {
        let (name, chord) = if let Some(c) = cmd {
            let item = command_item(m, c, mac);
            (item.label, item.hint)
        } else if let Tool::Place(k) = t {
            (tr(k.name()).into(), String::new())
        } else {
            unreachable!()
        };
        if plan.overflow && i >= 4 {
            if selected == t {
                extra = Some(icon)
            }
            more.push(Item {
                hint: chord,
                ..Item::new(name, Action::Tool(t)).selected(selected == t)
            });
            continue;
        }
        tools.push(ToolButton {
            icon,
            item: Item {
                hint: chord,
                ..Item::new(name, Action::Tool(t)).selected(t == selected)
            },
            divider: i == 3,
        });
    }
    if !more.is_empty() {
        tools.push(ToolButton {
            icon: extra.unwrap_or(Icon::More),
            item: Item::new(tr("More editing tools"), Action::Menu(Trigger::Tools, more))
                .selected(extra.is_some()),
            divider: false,
        })
    }
    CircuitToolbar {
        tools,
        rotate: command_item(m, Command::ToolRotate, mac),
    }
}

pub enum Tone {
    Danger,
    Muted,
    Success,
}
pub struct SimButton {
    pub primary: bool,
    pub caption: &'static str,
    pub description: Option<&'static str>,
    pub item: Item,
}
pub struct SimToolbar {
    pub buttons: Vec<SimButton>,
    pub menu: Item,
    pub rates: Vec<(f32, String)>,
    pub tone: Tone,
    pub status: Item,
}
pub fn sim_toolbar(m: &WorkspaceState, mac: bool, plan: &ToolbarLayout) -> SimToolbar {
    let compact = plan.overflow;
    let v = &m.editor.simulation.view;
    let mut buttons = Vec::new();
    for (c, k) in [
        (Command::Toggle, if v.enabled { "Pause" } else { "Run" }),
        (Command::Tick, "Tick"),
        (Command::Reset, "Reset"),
        (Command::AutomaticTicks, "Auto ticks"),
    ] {
        if compact && matches!(c, Command::Reset | Command::AutomaticTicks) {
            continue;
        }
        let item = command_item(m, c, mac);
        let enabled = !v.awaiting_snapshot && item.enabled;
        buttons.push(SimButton {
            primary: c == Command::Toggle,
            caption: tr(k),
            description: (c == Command::Tick).then(|| {
                tr(if v.breakpoint_hits.is_empty() {
                    "Queue one clock tick. If paused, signals settle when you resume."
                } else {
                    "Advance one tick and pause after signals settle."
                })
            }),
            item: item
                .enabled(enabled)
                .selected(c == Command::AutomaticTicks && v.automatic_ticks),
        });
    }
    let menu = if compact {
        Item::new(
            tr("More simulation controls"),
            Action::Menu(Trigger::Simulation, Vec::new()),
        )
    } else {
        Item::new(
            match m.settings.tick_hz.hz() {
                Some(hz) => format!("{} Hz ▾", frequency::format_target(hz.get())),
                None => format!("{} ▾", tr("Unlimited")),
            },
            Action::Menu(Trigger::Rate, Vec::new()),
        )
    }
    .enabled(!v.awaiting_snapshot);
    let rates = if m.settings.show_telemetry && v.clock_running() && plan.rates {
        v.telemetry()
            .into_iter()
            .enumerate()
            .skip(usize::from(!plan.fps))
            .map(|(i, (text, _))| (if i == 0 { 86. } else { 108. }, text))
            .collect()
    } else {
        Vec::new()
    };
    let error = v.limited || v.plugin_error_count > 0 || !v.issues.is_empty();
    let tone = if error {
        Tone::Danger
    } else if !v.enabled || v.awaiting_snapshot {
        Tone::Muted
    } else {
        Tone::Success
    };
    let status = tr(v.state_label());
    let action = if let Some(issue) = v.issues.first() {
        Action::Issue(issue.targets.clone())
    } else if let Some(id) = v.plugin_errors.keys().next() {
        Action::Issue(BTreeSet::from([*id]))
    } else {
        Action::Menu(Trigger::Status, Vec::new())
    };
    SimToolbar {
        buttons,
        menu,
        rates,
        tone,
        status: Item::new(status, action),
    }
}
pub fn telemetry_hint(v: &SimulationView) -> String {
    v.telemetry()
        .iter()
        .map(|(t, h)| format!("{t}  {}", tr(h)))
        .collect::<Vec<_>>()
        .join("\n")
}
pub fn status_hint(v: &SimulationView) -> String {
    match v.issues.first() {
        Some(issue) if v.breakpoint_hits.is_empty() => issue.message.clone(),
        Some(issue) => format!("{}\n{}", v.status(), issue.message),
        None => v.status(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn widening_never_hides_zoom_and_groups_expand_in_order() {
        for width in [420., 580., 676., 850., 1096., 1280.] {
            let plan = ToolbarLayout::compute(width, false);
            assert!(plan.zoom);
            assert_eq!(plan.wrapped, width <= 850.);
            assert_eq!(plan.overflow, width <= 1096.);
            assert_eq!(plan.rates, width >= 580.);
            assert_eq!(plan.fps, width >= 1280.);
            let art = ToolbarLayout::compute(width, true);
            assert_eq!(art.overflow, width < 580.);
            assert_eq!(art.wrapped, width < 1096.);
            for density in slew_editor::Density::ALL {
                let s = density.metrics();
                let bar = if plan.wrapped {
                    s.toolbar_wrapped
                } else {
                    s.toolbar_wide
                };
                assert_eq!(
                    available(s, width, 800., false),
                    800. - s.menu - bar - s.zoom_bar - 5.
                );
            }
        }
    }

    #[test]
    fn overflow_preserves_selected_tool_and_simulation_controls() {
        let mut m = WorkspaceState::default();
        m.editor.set_tool(Tool::Place(Kind::Text));
        let compact = ToolbarLayout::compute(530., false);
        let buttons = circuit_toolbar(&m, false, &compact).tools;
        assert_eq!(buttons.len(), 5);
        assert!(buttons[4].item.checked);
        let Action::Menu(Trigger::Tools, more) = &buttons[4].item.action else {
            panic!()
        };
        assert_eq!(more.len(), 5);
        assert!(more[0].checked && !more[0].hint.is_empty());
        m.appearance
            .set_tool(&mut m.editor, appearance::Tool::Polygon);
        let art = art_toolbar(&m, &ToolbarLayout::compute(530., true));
        assert!(art.tools.last().unwrap().checked);
        assert!(
            matches!(&art.tools.last().unwrap().action,Action::Menu(Trigger::Tools,items) if items.len()==4)
        );
        m.settings.show_telemetry = true;
        let v = &mut m.editor.simulation.view;
        v.has_clocks = true;
        v.automatic_ticks = true;
        v.enabled = true;
        v.awaiting_snapshot = false;
        let sim = sim_toolbar(&m, false, &compact);
        assert_eq!((sim.buttons.len(), sim.rates.len()), (2, 2));
        assert!(matches!(
            sim.menu.action,
            Action::Menu(Trigger::Simulation, _)
        ));
        let wide = sim_toolbar(&m, false, &ToolbarLayout::compute(1280., false));
        assert_eq!((wide.buttons.len(), wide.rates.len()), (4, 3));
        assert!(matches!(wide.menu.action, Action::Menu(Trigger::Rate, _)));
        m.editor.simulation.view.awaiting_snapshot = true;
        let pending = sim_toolbar(&m, false, &compact);
        assert!(pending.rates.is_empty() && !pending.menu.enabled);
        assert!(pending.buttons.iter().all(|b| !b.item.enabled));
    }
}
