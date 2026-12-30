use super::{Dialog, LayoutTab};
use crate::{
    dialogs,
    inspector::{Number, Value},
    menus::{Item, Trigger},
};
use slew_core::{Id, Kind};
use slew_editor::{
    FileAction, Settings, SimulationAction, TickHz,
    appearance::{self, Target},
    editor::Tool,
    project::CircuitCommand,
    shortcuts::Command,
};
use std::collections::BTreeSet;
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Zoom {
    Fit,
    Reset,
    Factor(f32),
    Set(f32),
}
impl Zoom {
    pub fn camera(self, v: slew_editor::drawing::Viewport) -> Option<slew_editor::Camera> {
        let mut camera = v.camera;
        match self {
            Zoom::Reset => camera = slew_editor::Camera::default(),
            Zoom::Factor(n) => camera.set_zoom(camera.zoom * n, v.rect.size()),
            Zoom::Set(n) => camera.set_zoom(n, v.rect.size()),
            Zoom::Fit => return None,
        }

        Some(camera)
    }
}
#[derive(Clone)]
pub enum Action {
    CancelLoad,
    Panel(dialogs::Event),
    Command(Command),
    File(FileAction),
    Dialog(Dialog),
    Sim(SimulationAction),
    Popup(Vec<Item>),
    Menu(Trigger, Vec<Item>),
    MenuRow(usize, usize),
    Close,
    Accept,
    About,
    Minimize,
    Maximize,
    Rate(TickHz),
    CustomRate,
    Zoom(Zoom),
    Grid,
    WireOverlappingPorts,
    Project(Id, CircuitCommand),
    Main(Id),
    Visibility(Id, slew_core::CircuitVisibility),
    Detach(Id),
    Open(Id, bool),
    Instance(Id),
    Ancestor(usize),
    Mode(bool),
    Delete,
    Tool(Tool),
    ToggleBaseVisibility(Kind),
    Plugin(usize, usize),
    Invoke(Id, String),
    Artwork(appearance::Command),
    Draw(appearance::Tool),
    Target(Target),
    Vertex(Id, usize),
    Revert,
    Generate,
    Snap,
    Property(usize, Value),
    PickColor(usize, Vec<u8>),
    Issue(BTreeSet<Id>),
    Tab(LayoutTab),
    Clear,
    Section(usize),
    Issues,
    Group(String),
}
#[derive(Clone, PartialEq)]
pub enum Field {
    Panel(dialogs::Input),
    Search(LayoutTab),
    Rename(Id),
    Property(usize),
    Number(usize, Number),
    Color(usize, usize),
    Argument(Id, String),
    Input(Id, u8),
    ColorHex(usize),
    Channel(usize),
    Ports,
    Name,
    Rate,
    Zoom,
}
impl Field {
    pub fn grid(&self) -> bool {
        matches!(
            self,
            Self::Property(_)
                | Self::Number(..)
                | Self::Color(..)
                | Self::Argument(..)
                | Self::Input(..)
        )
    }
    pub fn same_slot(&self, other: &Self) -> bool {
        matches!((self,other),(Self::Number(i,_),Self::Number(j,_)) if i==j) || self == other
    }
    pub fn spin(&self, s: Settings) -> Option<Number> {
        match self {
            Field::Channel(_) => Some(Number {
                min: 0,
                max: 255,
                step: 1,
                unit: None,
                hex: false,
                value: 0,
            }),
            Field::Number(_, n) => Some(*n),
            Field::Panel(dialogs::Input::Number(i)) => dialogs::settings::spin(*i, s),
            _ => None,
        }
    }
    pub fn unit(&self) -> Option<&'static str> {
        match self {
            Field::Panel(dialogs::Input::Number(i)) => dialogs::settings::unit(*i),
            Field::Number(_, n) => n.unit,
            _ => None,
        }
    }
}
