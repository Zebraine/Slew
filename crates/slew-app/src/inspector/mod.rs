//! A field visitor shared by the rendered grid and edit path. Revisit the
//! current selection on each change so unrelated snapshot data isn't copied
//! into undo. Only editable fields allocate slots (never status or hints).
mod appearance;
mod component;
mod runtime;
use crate::{
    WorkspaceState,
    workspace::{Action, Dialog, Field},
};
use slew_core::{ArtworkFont, Component, Facing, Id, Kind};
use slew_editor::{editor::Tool, i18n::tr, plugins, shortcuts::Command, tf};
use std::ops::RangeInclusive;

#[derive(Clone, Debug)]
pub enum Value {
    Text(String),
    Number(i64),
    Index(usize),
    Check(bool),
    Color(Vec<u8>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Number {
    pub value: i64,
    pub min: i64,
    pub max: i64,
    pub hex: bool,
    pub step: i64,
    pub unit: Option<&'static str>,
}
impl Number {
    pub fn format(self) -> String {
        if self.hex {
            format!("{:X}", self.value)
        } else {
            self.value.to_string()
        }
    }
    pub fn parse(self, s: &str) -> Option<i64> {
        i64::from_str_radix(s.trim(), if self.hex { 16 } else { 10 })
            .ok()
            .filter(|n| (self.min..=self.max).contains(n))
    }
    pub fn offset(self, steps: i64) -> i64 {
        self.value
            .saturating_add(steps.saturating_mul(self.step))
            .clamp(self.min, self.max)
    }
    pub fn at(self, fraction: f64) -> i64 {
        let value = self.min as f64 + (self.max as f64 - self.min as f64) * fraction.clamp(0., 1.);
        ((value / self.step as f64).round() * self.step as f64) as i64
    }
}
pub enum Control {
    Text(String, usize, bool),
    Number(Number),
    Choice(Vec<String>, usize),
    FontFamily(String),
    Facing { selected: usize, allow_center: bool },
    Check(bool),
    Color(Vec<u8>),
}
pub enum Row {
    Header(String),
    Section(usize, String),
    Bits(Vec<(String, Action)>),
    Mapping(usize),
    Coordinates,
    Paint(bool),
    Order,
    Ports,
    Note(String),
    Error(String),
    Button(String, Action, bool),
    Field(usize, String, Control),
    Argument(Id, String, String, String),
    Input(Id, u8, String),
    Hold(Id),
}
#[derive(Default)]
pub struct Form {
    pub rows: Vec<Row>,
    slot: usize,
    change: Option<(usize, Value)>,
}
impl Form {
    fn field(&mut self, label: impl Into<String>, kind: Control) -> Option<Value> {
        let i = self.slot;
        self.slot += 1;
        self.rows.push(Row::Field(i, label.into(), kind));
        if self.change.as_ref().is_some_and(|(slot, _)| *slot == i) {
            self.change.take().map(|(_, v)| v)
        } else {
            None
        }
    }
    fn note(&mut self, label: impl Into<String>) {
        self.rows.push(Row::Note(label.into()))
    }
    fn header(&mut self, label: impl Into<String>) {
        self.rows.push(Row::Header(label.into()))
    }
    fn button(&mut self, label: impl Into<String>, a: Action, enabled: bool) {
        self.rows.push(Row::Button(label.into(), a, enabled))
    }
    fn text(&mut self, k: &str, v: &mut String, n: usize, multi: bool) {
        if let Some(Value::Text(s)) = self.field(tr(k), Control::Text(v.clone(), n, multi)) {
            *v = s.chars().take(n).collect()
        }
    }
    fn toggle(&mut self, k: &str, v: &mut bool) -> bool {
        self.check(tr(k), v)
    }
    fn check(&mut self, k: &str, v: &mut bool) -> bool {
        if let Some(Value::Check(b)) = self.field(k, Control::Check(*v)) {
            *v = b;
            true
        } else {
            false
        }
    }
    fn color(&mut self, k: &str, v: &mut [u8]) {
        if let Some(Value::Color(c)) = self.field(tr(k), Control::Color(v.to_vec()))
            && c.len() == v.len()
        {
            v.copy_from_slice(&c)
        }
    }
    fn num<T: Copy + Into<i64> + TryFrom<i64>>(
        &mut self,
        k: &str,
        v: &mut T,
        range: RangeInclusive<T>,
    ) -> bool {
        self.number(tr(k), v, range, false, 1)
    }
    fn number<T: Copy + Into<i64> + TryFrom<i64>>(
        &mut self,
        k: &str,
        v: &mut T,
        range: RangeInclusive<T>,
        hex: bool,
        step: i64,
    ) -> bool {
        let n = Number {
            value: (*v).into(),
            min: (*range.start()).into(),
            max: (*range.end()).into(),
            hex,
            step,
            unit: None,
        };
        if let Some(Value::Number(i)) = self.field(k, Control::Number(n))
            && i.clamp(n.min, n.max) != n.value
            && let Ok(value) = T::try_from(i.clamp(n.min, n.max))
        {
            *v = value;
            true
        } else {
            false
        }
    }
    fn choice<T: PartialEq>(
        &mut self,
        label: &str,
        v: &mut T,
        items: impl IntoIterator<Item = T>,
        name: impl Fn(&T) -> String,
    ) {
        let mut items: Vec<_> = items.into_iter().collect();
        let selected = items.iter().position(|t| t == v).unwrap_or(items.len());
        if let Some(Value::Index(i)) = self.field(
            label,
            Control::Choice(items.iter().map(name).collect(), selected),
        ) && i < items.len()
        {
            *v = items.swap_remove(i)
        }
    }
    fn pair(&mut self, k: &str, v: &mut bool, a: &str, b: &str) {
        self.choice(tr(k), v, [false, true], |on| {
            tr(if *on { b } else { a }).into()
        })
    }
    fn facing(&mut self, k: &str, v: &mut Facing) {
        self.direction(k, v, None)
    }
    fn direction(&mut self, k: &str, v: &mut Facing, center: Option<&mut bool>) {
        let selected = if center.as_deref() == Some(&true) {
            Facing::ALL.len()
        } else {
            Facing::ALL.iter().position(|f| f == v).unwrap()
        };
        let control = Control::Facing {
            selected,
            allow_center: center.is_some(),
        };
        if let Some(Value::Index(i)) = self.field(tr(k), control) {
            if let Some(f) = Facing::ALL.get(i) {
                *v = *f;
                if let Some(center) = center {
                    *center = false;
                }
            } else if i == Facing::ALL.len()
                && let Some(center) = center
            {
                *v = Facing::North;
                *center = true;
            }
        }
    }
    fn font(&mut self, font: &mut ArtworkFont, max: u8) {
        if let Some(Value::Text(name)) =
            self.field(tr("Font family"), Control::FontFamily(font.family.clone()))
            && slew_editor::FontPreset::valid_name(&name)
        {
            font.family = name;
        }
        self.num("Font size", &mut font.size, 1..=max);
        self.toggle("Bold", &mut font.bold);
        self.toggle("Italic", &mut font.italic);
    }
    pub fn target(m: &WorkspaceState) -> Option<&Component> {
        let e = &m.editor;
        if matches!(e.tool, Tool::Place(_)) {
            Some(&e.template)
        } else if e.session.selection.len() == 1 {
            e.session.circuit.component(*e.session.selection.first()?)
        } else {
            None
        }
    }
    pub fn build(m: &WorkspaceState) -> Self {
        let mut f = Self::default();
        let e = &m.editor;
        let s = &e.session;
        let name = &s.project.circuit(s.context.active).unwrap().name;
        if s.context.appearance_mode {
            f.header(tf!("Appearance: {}", name));
            f.rows.push(Row::Section(1, tr("Properties").into()));
            f.artwork(m);
            return f;
        }
        if let Some(c) = Self::target(m) {
            let placing = matches!(e.tool, Tool::Place(_));
            let title = if let Some(p) = &c.plugin {
                plugins::text(plugins::metadata(&m.libraries, c), &p.tool.name)
            } else if matches!(c.kind, Kind::Subcircuit(_)) {
                &c.interface.name
            } else {
                tr(c.kind.name())
            };
            f.header(title);
            if c.kind.rotatable() {
                f.button(
                    tr("Rotate clockwise"),
                    Action::Command(Command::ToolRotate),
                    e.can_rotate(),
                )
            }
            if !placing {
                f.button(tr("Duplicate"), Action::Command(Command::Duplicate), true);
                f.button(tr("Delete"), Action::Delete, true);
            }
            if !placing {
                let start = f.rows.len();
                f.runtime(m, c);
                if f.rows.len() > start {
                    f.rows.insert(start, Row::Section(0, tr("Live").into()));
                }
            }
            f.rows.push(Row::Section(1, tr("Properties").into()));
            f.component(&mut c.clone(), placing, &m.libraries);
        } else if s.selection.is_empty() {
            f.header(name.clone());
            f.note(tf!(
                "{} components · {} wires",
                s.circuit.components.len(),
                s.circuit.wires.len()
            ));
            f.label(&mut s.circuit.label.clone());
        } else {
            f.header(tf!("Selection: {} item(s)", s.selection.len()));
            f.button(
                tr("Rotate clockwise"),
                Action::Command(Command::ToolRotate),
                e.can_rotate(),
            );
            f.button(tr("Delete"), Action::Delete, true);
            if s.selection.len() == 1
                && let Some(w) = s.circuit.wires.iter().find(|w| s.selection.contains(&w.id))
            {
                f.note(tf!("Start: {}, {}", w.a.x, w.a.y));
                f.note(tf!("End: {}, {}", w.b.x, w.b.y));
                let mut cache = slew_editor::drawing::CircuitCache::default();
                cache.synchronize(&s.circuit, &s.selection);
                f.note(tf!("Connected wires: {}", cache.selected_net().len()));
                if let Some(v) = e.simulation.view.wires.get(&w.id) {
                    f.note(format!("{} · {}", tf!("Signal: {}", v.text), v.binary))
                }
                f.note(tr("Click or drag the wire to branch. Ctrl-drag to move it. Drag an endpoint to reshape it."));
                if e.display.highlight_net {
                    f.note(tr("The highlight follows the connected net, including matching tunnel labels."))
                }
            }
        }
        f
    }
    fn label(&mut self, l: &mut slew_core::CircuitLabel) {
        self.rows
            .push(Row::Section(2, tr("Label & typography").into()));
        self.text("Circuit label", &mut l.text, 4096, false);
        self.font(&mut l.font, 255);
        self.facing("Label up", &mut l.up);
        self.color("Label color", &mut l.color);
    }
    pub fn apply(m: &mut WorkspaceState, slot: usize, value: Value, editing: bool) {
        let mut f = Self {
            change: Some((slot, value)),
            ..Default::default()
        };
        if m.editor.session.context.appearance_mode {
            f.edit_artwork(m, editing);
            return;
        }
        let placing = matches!(m.editor.tool, Tool::Place(_));
        if let Some(mut c) = Self::target(m).cloned() {
            f.component(&mut c, placing, &m.libraries);
            if placing {
                m.editor.template = c
            } else {
                m.editor.update_property(c)
            }
        } else if m.editor.session.selection.is_empty() {
            let mut label = m.editor.session.circuit.label.clone();
            f.label(&mut label);
            m.editor.update_circuit_label(label)
        }
        if !editing {
            m.editor.commit_properties()
        }
    }
}

pub fn target_id(m: &WorkspaceState) -> String {
    let e = &m.editor;
    if e.session.context.appearance_mode {
        let a = &m.appearance;
        format!(
            "art/{}/{:?}/{:?}/{}",
            e.session.context.active,
            a.tool,
            a.selected.first(),
            a.selected.len()
        )
    } else {
        let plugin = Form::target(m)
            .and_then(|c| c.plugin.as_ref())
            .map(|p| (&p.plugin, &p.tool.id));
        format!(
            "inspector/{}/{:?}/{:?}/{}/{plugin:?}",
            e.session.context.active,
            e.tool,
            e.session.selection.first(),
            e.session.selection.len()
        )
    }
}
impl Row {
    pub fn editor(&self) -> Option<(Field, String, usize, bool)> {
        Some(match self {
            Row::Field(i, _, Control::Text(v, n, m)) => (Field::Property(*i), v.clone(), *n, *m),
            Row::Field(i, _, Control::Number(n)) => (Field::Number(*i, *n), n.format(), 24, false),
            Row::Field(i, _, Control::Color(c)) => (
                Field::Color(*i, c.len()),
                c.iter().map(|b| format!("{b:02X}")).collect(),
                c.len() * 2,
                false,
            ),
            Row::Input(id, b, v) => (Field::Input(*id, *b), v.clone(), 10, false),
            Row::Argument(id, k, _, v) => (Field::Argument(*id, k.clone()), v.clone(), 1024, false),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests;
