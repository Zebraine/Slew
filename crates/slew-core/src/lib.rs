//! Circuit geometry and signal values. No GUI, file format or simulation runtime dependencies.

mod agent_ids;
pub use agent_ids::{AgentIdKind, AgentIds};

pub mod generation;
pub mod layout;
pub mod plugin;
pub mod routing;
mod signal;
pub use signal::{Bit, Value};

mod appearance;
pub use appearance::{
    Appearance, Artwork, ArtworkFont, Geometry, MAX_SHAPES, Paint, Rgb, TextAnchor,
};

mod library;
mod library_ref;
mod project;
pub use library::LibraryImport;
pub use library_ref::{CircuitLibrarySource, CircuitOrigin, CircuitVisibility};
pub use project::{
    CircuitDefinition, CircuitLabel, Interface, InterfacePort, MAX_CIRCUITS, Project,
};

mod arithmetic;
mod bus;
mod gates;
mod latches;
mod parity;
mod pins;
mod transistors;
pub use arithmetic::{Arithmetic, ArithmeticLogic, ArithmeticOptions, BitSearch, Shift};
pub use bus::{BusControl, ControlledLogic, Pull};
pub use gates::{Gate, GateLogic, GateOptions, GateSize};
pub use latches::{Latch, LatchEnable, LatchRole};
pub use parity::{Parity, ParityLogic, ParityOptions, ParityOutput};
pub use pins::{PinOptions, PinPull};
pub use transistors::{TransistorOptions, TransistorType};

mod plexers;
pub use plexers::{Plexer, PlexerLogic, PlexerPort, PlexerRole, PlexerTerminal, Plexing};

mod sequential;
pub use sequential::{ControlPosition, CounterOverflow, FlipFlop, Sequential, Trigger};

mod io;
mod joystick;
mod terminal;
pub use io::{Io, MatrixInput};
pub use terminal::TerminalOptions;
mod pla;
pub use pla::{Pla, PlaInput};
mod memory;
pub use memory::{
    Memory, MemoryContents, MemoryInterface, MemoryKind, MemoryLogic, MemoryPort, MemoryRole,
    MemoryTerminal,
};

mod primitives;
pub use primitives::{
    BitSliceOptions, BreakpointMode, BreakpointOptions, CalloutArrow, CalloutElbow, CalloutOptions,
    LedBarOptions, LedBarOrder, ReductionOp, ReductionOptions, ResetPulseOptions,
};

mod wiring;
pub use wiring::{Extension, Radix, SplitAppearance, Splitter};

mod circuit;
mod connectivity;
pub use connectivity::{Connectivity, Terminal};
mod component;
mod geometry;
mod spatial;
pub use spatial::WireIndex;
mod kind;

pub use circuit::{Circuit, WireBranch, WireCut, WireNormalization};
mod validation;
pub use component::{
    Component, FrameOptions, HorizontalAlign, LabelEstimate, PortRole, VerticalAlign,
};
pub use geometry::{Facing, GRID, Point, Wire};
pub use kind::Kind;
pub use validation::ValidationContext;

pub type Id = u64;

/// Portable document budgets shared by generators and the file boundary.
pub const MAX_CIRCUIT_ITEMS: usize = 4096;
pub const MAX_PROJECT_ITEMS: usize = 65_536;
