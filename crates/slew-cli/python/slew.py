"""Synchronous Python 3.10+ client for slew-cli.

Use 'with managed() as ctx' under 'slew-cli run' and ctx.client.create(path),
or 'with Client(binary=...) as client' for a standalone process. Make one call
at a time per client. Tool failures raise CliError. Close projects before clients.
"""

from __future__ import annotations

import json
import os
import socket
import subprocess
from collections.abc import Mapping, Sequence
from contextlib import AbstractContextManager
from dataclasses import asdict, dataclass, field
from io import BufferedRWPair
from itertools import pairwise
from pathlib import Path
from typing import IO, Any, Literal, TypeAlias, TypedDict, cast

Data: TypeAlias = dict[str, Any]
File: TypeAlias = str | Path
Point: TypeAlias = tuple[int, int] | list[int]
RGB: TypeAlias = tuple[int, int, int] | list[int]
Selector: TypeAlias = int | str
Facing: TypeAlias = Literal["east", "west", "north", "south"]
PortRole: TypeAlias = Literal["input", "output", "bidirectional"]
SnapshotFacing: TypeAlias = Literal["East", "West", "North", "South"]
ThemeMode: TypeAlias = Literal["light", "dark"]
ColorScheme: TypeAlias = Literal[
    "default", "ayu", "gruvbox", "nord", "catppuccin", "solarized"
]
Language: TypeAlias = Literal["en", "zh-CN"]
TunnelPolicy: TypeAlias = Literal["never", "global_only", "congested", "auto"]
RoutingPreset: TypeAlias = Literal["compact", "balanced", "low_crossing", "zero_tunnel"]
RouteFallback: TypeAlias = Literal["error", "tunnel"]
RouteStyle: TypeAlias = Literal["auto", "wire", "tunnel"]
RouteMode: TypeAlias = Literal["guided", "direct"]
RouteCorner: TypeAlias = Literal["auto", "hv", "vh"]
BuiltinKind: TypeAlias = Literal[
    "7-Segment Display",
    "7-Segment Display Decoder",
    "AND Gate",
    "Adder",
    "Bit Adder",
    "Bit Extender",
    "Bit Finder",
    "Bit Selector",
    "Buffer",
    "Button",
    "Clock",
    "Comparator",
    "Constant",
    "Controlled Buffer",
    "Controlled Inverter",
    "Counter",
    "D Flip-Flop",
    "D Latch",
    "Decoder",
    "Demultiplexer",
    "Dip Switch",
    "Divider",
    "Even Parity",
    "Ground",
    "Hex Digit Display",
    "J-K Flip-Flop",
    "Joystick",
    "Keyboard",
    "LED",
    "LED Matrix",
    "Multiplexer",
    "Multiplier",
    "NAND Gate",
    "NOR Gate",
    "NOT Gate",
    "Negator",
    "OR Gate",
    "Odd Parity",
    "PLA ROM",
    "Pin",
    "Plugin component",
    "Power",
    "Priority Encoder",
    "Probe",
    "Pull Resistor",
    "RAM",
    "RGB LED",
    "ROM",
    "Random Generator",
    "Register",
    "S-R Flip-Flop",
    "S-R Latch",
    "Shift Register",
    "Shifter",
    "Slider",
    "Splitter",
    "Subcircuit",
    "Subtractor",
    "Switch",
    "T Flip-Flop",
    "TTY",
    "Text",
    "Transistor",
    "Transmission Gate",
    "Tunnel",
    "XNOR Gate",
    "XOR Gate",
]


class PointDict(TypedDict):
    """Named canvas coordinates returned by point_dict([x, y])."""

    x: int
    y: int


class BoundsDict(TypedDict):
    """Inclusive corners returned by bounds_dict(component["bounds"])."""

    min: PointDict
    max: PointDict


def point_dict(point: Point) -> PointDict:
    """Unpack a protocol coordinate pair into named world coordinates."""
    x, y = point
    return {"x": x, "y": y}


def bounds_dict(bounds: Sequence[Point]) -> BoundsDict:
    """Name both corners of a snapshot or nonempty metrics bounding box."""
    low, high = bounds
    return {"min": point_dict(low), "max": point_dict(high)}


class _Port(TypedDict):
    """Stable routing name, world exit side and role on the containing net."""

    index: int
    name: str
    bits: int | None
    role: PortRole
    side: Facing


class PortSnapshot(_Port):
    """Placed terminal with an absolute world position and possibly inferred width."""

    position: list[int]


class ComponentGeometryPort(_Port):
    """Terminal offset from the component anchor after rotation."""

    offset: list[int]


class InterfacePort(TypedDict):
    """Child Pin identity and direction with an offset relative to the symbol anchor."""

    pin: int
    label: str
    bits: int
    output: bool
    offset: list[int]


class PluginSourceInfo(TypedDict):
    """A recorded Wasm dependency. An empty fallback means no alternate path."""

    plugin: str
    version: str
    path: str
    fallback: str


class PluginIdentity(TypedDict):
    """Module ID and version plus the selected tool ID and name."""

    id: str
    version: str
    tool: str
    name: str


class PluginInfo(PluginIdentity):
    """Plugin instance identity and string properties persisted in the document."""

    properties: dict[str, str]


class _GeometrySource(TypedDict, total=False):
    """Additional identity for a Wasm tool or a circuit definition."""

    plugin: PluginIdentity
    circuit_id: int
    circuit_name: str


class ComponentGeometry(_GeometrySource):
    """Bounds relative to [0, 0]. Add anchor_offset to a desired top left to place."""

    kind: BuiltinKind | str
    facing: SnapshotFacing
    bounds: list[list[int]]
    label_bounds: list[list[int]] | None
    visual_bounds: list[list[int]]
    visual_size: list[int]
    size: list[int]
    anchor_offset: list[int]
    ports: list[ComponentGeometryPort]


class _CatalogSource(TypedDict, total=False):
    """Extra instructions for kinds that need an external plugin."""

    requires_plugin_source: bool
    description: str


class CatalogKind(_CatalogSource):
    """A canonical component name, aliases and writable property schemas."""

    name: BuiltinKind | str
    aliases: list[str]
    addable: bool
    editable: bool
    requires_circuit_id: bool
    properties: dict[str, Data]


class ComponentCatalogResult(TypedDict):
    """Built-in component directory and schema version."""

    schema: int
    kinds: list[CatalogKind]


class PluginToolPort(TypedDict):
    """Unrotated terminal from a Wasm tool manifest."""

    id: str
    label: str
    at: list[int]
    width: int
    output: bool


class PluginToolAction(TypedDict):
    """A tool action and its optional argument description."""

    id: str
    label: str
    argument: str | None


class _ToolInteraction(TypedDict, total=False):
    """Keyboard binding when the tool declares one."""

    keyboard: Data


class PluginToolMetadata(_ToolInteraction):
    """Unrotated manifest bounds, terminals, actions and property schemas."""

    id: str
    name: str
    bounds: list[list[int]]
    size: list[int]
    ports: list[PluginToolPort]
    actions: list[PluginToolAction]
    properties: dict[str, Data]
    property_schema: dict[str, Data]


class PluginCatalogResult(TypedDict):
    """Wasm module identity and available tools."""

    id: str
    version: str
    name: str
    tools: list[PluginToolMetadata]


class _ComponentFields(TypedDict, total=False):
    """Kind-specific fields. Consult property_schema for writable keys and constraints."""

    active_high: bool
    address_bits: int
    background: list[int]
    bit_inputs: int
    buffer_len: int
    color: list[int]
    columns: int
    contents: list[list[int]]
    control_left: bool
    controls: str
    counter_max: int
    counter_old: bool
    counter_overflow: str
    disabled_zero: bool
    enable: bool
    fanout: int
    font: Data
    gate_bottom_right: bool
    group_bits: int
    halign: str
    high_ticks: int
    in_width: int
    input_bits: int
    input_plane: list[list[str]]
    inputs: int
    interface: str
    label: str
    label_facing: SnapshotFacing
    low_ticks: int
    mapping: list[int | None]
    matrix_circular: bool
    matrix_columns: int
    matrix_input: str
    matrix_persistence: int
    matrix_rows: int
    multibit: bool
    negate_control: bool
    negate_controls: bool
    negation_mask: int
    new_layout: bool
    no_input_zero: bool
    off_color: list[int]
    on_color: list[int]
    out_width: int
    output: bool | str
    output_plane: list[list[bool]]
    outputs: int
    pull: str
    radix: str
    random_seed: int
    rows: int
    search: str
    select_bits: int
    select_high: bool
    shift: str
    signed: bool
    simple: bool
    size: str
    slider_reverse: bool
    slider_value: int
    switch_count: int
    terms: int
    text: str
    three_state: bool
    top_right: bool
    transistor_type: str
    trigger: str
    type: str
    valign: str
    value: int
    xor_odd: bool
    constant: int
    circuit_id: int
    circuit_name: str
    interface_ports: list[InterfacePort]
    plugin: PluginInfo
    source: PluginSourceInfo | None
    tool: Data
    plugin_error: str


class ComponentSnapshot(_ComponentFields):
    """Component geometry, stable port names and editable fields for its kind.

    Position is [x, y] and bounds are [minimum, maximum], both inclusive.
    Use agent_id across sessions and id within the owning circuit.
    """

    id: int
    agent_id: str
    kind: BuiltinKind | str
    position: list[int]
    bounds: list[list[int]]
    label_bounds: list[list[int]] | None
    visual_bounds: list[list[int]]
    facing: SnapshotFacing
    bits: int
    ports: list[PortSnapshot]
    patchable_properties: list[str]
    property_types: dict[str, str]
    property_schema: dict[str, Data]


# The wire protocol uses a Python keyword as a field name.
_WireEnds = TypedDict("_WireEnds", {"from": list[int], "to": list[int]})


class WireSnapshot(_WireEnds):
    """A normalized segment with id, agent_id and endpoint pairs under 'from' and 'to'."""

    id: int
    agent_id: str


class CircuitLabelSnapshot(TypedDict):
    """Label displayed inside every instance, independent of the symbol title."""

    text: str
    up: SnapshotFacing
    font: Data
    color: list[int]


class AppearancePortSnapshot(InterfacePort):
    """Pin offset in the interface, plus position and side in the symbol drawing."""

    position: list[int]
    side: Facing


class _PackageFields(TypedDict, total=False):
    """Rectangular package details when identifiable from the artwork."""

    width: int
    height: int
    title: str
    fill: list[int]
    stroke: list[int]
    pin_labels: bool


class CircuitAppearanceSnapshot(_PackageFields):
    """Symbol bounds relative to the anchor and Pin bindings in interface order."""

    custom: bool
    bounds: list[list[int]]
    size: list[int]
    anchor: list[int]
    facing: SnapshotFacing
    shape_count: int
    ports: list[AppearancePortSnapshot]


class CircuitSnapshot(TypedDict):
    """Definition, label and interface geometry available before instantiation."""

    id: int
    agent_id: str
    name: str
    main: bool
    label: CircuitLabelSnapshot
    custom_appearance: bool
    appearance: CircuitAppearanceSnapshot
    components: list[ComponentSnapshot]
    wires: list[WireSnapshot]
    interface_bounds: list[list[int]]
    interface_size: list[int]
    interface_ports: list[InterfacePort]


class _Session(TypedDict):
    """Shared project binding. The source hash is absent on disk until first save."""

    session_id: str
    path: str
    source_sha256: str | None


class ProjectInfo(_Session, total=False):
    """Initial session metadata. Forks identify the parent and optional checkpoint."""

    schema: int
    main: int
    partial: bool
    warnings: list[str]
    saved: bool
    id_seed: str
    parent_session_id: str
    checkpoint_id: str
    root: CircuitInfo
    root_name: str
    ticks: int
    steps: int
    enabled: bool
    failure: str | None
    limited: bool
    pending_count: int


class _Seed(TypedDict, total=False):
    """Reproducible ID seed when supplied at creation."""

    id_seed: str


class ProjectSnapshot(_Session, _Seed):
    """All definitions and sources in memory. Check partial and warnings before editing."""

    schema: int
    main: int
    partial: bool
    warnings: list[str]
    saved: bool
    circuits: list[CircuitSnapshot]
    plugin_sources: list[PluginSourceInfo]


class _Location(TypedDict, total=False):
    """Optional net, port and affected bits or conflicting widths."""

    net_id: int
    port: int
    bits: list[int]


class Diagnostic(_Location):
    """One electrical or structural finding with local component IDs."""

    severity: Literal["error", "warning"]
    code: str
    circuit_id: int
    circuit_name: str
    components: list[int]
    message: str


class CheckSummary(TypedDict):
    """Counts of findings by severity, including nonfatal warnings."""

    errors: int
    warnings: int


class CheckResult(TypedDict):
    """Successful inspection can still report circuit errors. Check result["ok"]."""

    ok: bool
    summary: CheckSummary
    diagnostics: list[Diagnostic]


class NetEndpoint(TypedDict):
    """Logical terminal with a display name and the exact routing_port selector."""

    component_id: int
    agent_id: str
    kind: BuiltinKind | str
    label: str
    port_index: int
    port_name: str
    routing_port: str
    side: Facing
    role: PortRole
    bits: int


class _NetWidths(TypedDict, total=False):
    """A consistent net has bits and optional splitter bit_ids. Mismatches list widths."""

    bits: int
    bit_ids: list[int]
    widths: list[int]


class NetInfo(_NetWidths):
    """Definition-local logical net including same-name tunnel connections."""

    net_id: int
    tunnels: list[str]
    endpoints: list[NetEndpoint]


class PinInfo(TypedDict):
    """Pin or probe column with local ID, display label and bit width."""

    id: int
    label: str
    bits: int


class NetPin(PinInfo):
    """Interface Pin with direction and three-state behavior."""

    agent_id: str
    output: bool
    three_state: bool


class ClockInfo(TypedDict):
    """Clock phases measured in simulation ticks."""

    id: int
    label: str
    high_ticks: int
    low_ticks: int


class ChildInfo(TypedDict):
    """A placed child and the definition that supplies its interface."""

    instance_id: int
    agent_id: str
    label: str
    target_circuit_id: int
    target_circuit_name: str | None


class CircuitInfo(TypedDict):
    """Numeric circuit ID and name in this session."""

    id: int
    name: str


class _Definition(CircuitInfo):
    """Persistent circuit identity and main marker."""

    agent_id: str
    is_main: bool


class CircuitNetlist(_Definition):
    """Logical connectivity, external Pins, clocks and instantiated children."""

    interface: list[NetPin]
    clocks: list[ClockInfo]
    subcircuits: list[ChildInfo]
    nets: list[NetInfo]


class NetlistResult(TypedDict):
    """One entry per selected definition, without expanding child instances."""

    circuits: list[CircuitNetlist]


class LongestNetMetric(TypedDict):
    """One net ranked by length. Fanout excludes tunnels and span measures endpoint spread."""

    id: int
    label: str | None
    bits: int | None
    fanout: int
    span: int
    wire_length: int
    crossings: int


class _Counts(TypedDict):
    """Component and normalized segment counts including tunnel components."""

    components: int
    tunnels: int
    wires: int


class _Geometry(_Counts):
    """Additive definition metrics in world units."""

    non_tunnel_components: int
    junctions: int
    total_wire_length: int
    wire_crossings: int


class ComponentOverlap(TypedDict):
    """Two component IDs in increasing order and their positive-area intersection."""

    a: int
    b: int
    bounds: list[list[int]]


class WireBodyCollision(_WireEnds):
    """A segment that enters an unrelated component body."""

    wire_id: int
    component_id: int


class DanglingWireEnd(TypedDict):
    """A wire endpoint with no other wire or port at its position."""

    wire_id: int
    point: list[int]


class UnconnectedPort(TypedDict):
    """A terminal with no physical contact, identified by its routing name and index."""

    component_id: int
    port_index: int
    port_name: str
    role: PortRole
    side: Facing
    position: list[int]


class CrossingPoint(TypedDict):
    """A crossing of distinct logical nets with both segment IDs in increasing order."""

    point: list[int]
    wires: list[int]


class LayoutDiagnostics(TypedDict):
    """Sorted layout findings in world coordinates for one definition."""

    overlapping_components: list[ComponentOverlap]
    wire_body_collisions: list[WireBodyCollision]
    dangling_wire_ends: list[DanglingWireEnd]
    unconnected_ports: list[UnconnectedPort]
    crossing_points: list[CrossingPoint]


class CircuitMetrics(_Definition, _Geometry):
    """Geometry and longest nets of one sheet. Empty sheets have no bounds."""

    multi_endpoint_nets: int
    max_net_span: int
    bounds: list[list[int]] | None
    top_longest_nets: list[LongestNetMetric]
    layout: LayoutDiagnostics


class MetricsTotals(_Geometry):
    """Counts summed once per selected definition, regardless of instance count."""

    circuits: int
    overlapping_components: int
    wire_body_collisions: int
    dangling_wire_ends: int
    unconnected_ports: int


class MetricsResult(TypedDict):
    """Compare totals and per-sheet wiring costs across placement or routing policies."""

    circuits: list[CircuitMetrics]
    totals: MetricsTotals


class RouteSummary(TypedDict):
    """Batch routing outcomes and additions counted before final normalization."""

    routed_wire: int
    routed_tunnel: int
    already_connected: int
    total_wires_added: int
    total_tunnels_added: int
    total_crossings: int


class RouteOutcome(TypedDict):
    """Result for one requested net, in request order."""

    name: str | None
    mode: Literal["wire", "tunnel", "already_connected"]
    wires_added: int
    tunnels_added: int
    crossings: int
    span: int
    tunnel_label: str | None


class MovedComponent(TypedDict):
    """Map a parent component ID to its new identity and child position."""

    source_id: int
    id: int
    agent_id: str
    circuit: int
    position: list[int]


class ExtractedGroup(TypedDict):
    """Child definition, generated interface size and replacement instance."""

    circuit_id: int
    name: str
    component_count: int
    port_count: int
    moved_components: list[MovedComponent]
    instance_id: int
    position: list[int]


class _Operation(TypedDict):
    """Operation name corresponding to a submitted patch entry."""

    op: str


class ItemSelector(TypedDict, total=False):
    """An echoed patch reference using exactly one local ID, persistent ID, alias or label."""

    id: int
    agent_id: str
    alias: str
    label: str


class Endpoint(ItemSelector):
    """A component selector and its port index or name in an echoed route request."""

    port: Selector


_Connections = TypedDict(
    "_Connections",
    {"from": Endpoint | list[int], "to": Endpoint | list[int]},
    total=False,
)


class PortPlacement(TypedDict, total=False):
    """Echoed Pin binding on a custom subcircuit symbol."""

    pin: ItemSelector
    side: Facing
    offset: int
    position: list[int]


class GroupSelection(TypedDict, total=False):
    """Explicit selection supplied to the partitioner before IDs are remapped."""

    name: str
    components: list[ItemSelector]
    alias: str
    instance_alias: str
    position: list[int]


class _Generated(TypedDict):
    """Shared identity and geometry of generated Pins and tunnels."""

    id: int
    agent_id: str
    label: str
    position: list[int]
    bits: int


class RoutedTunnel(_Generated, total=False):
    """Tunnel anchor with owning circuit when routing a batch."""

    circuit: int


class BoundaryPin(_Generated):
    """Pin generated at a cut between extracted components and their parent."""

    circuit: int
    output: bool


class PatchChange(_Operation, _Connections, total=False):
    """Additions expose IDs, bounds and placed ports. set_appearance echoes Pin placements."""

    id: int
    agent_id: str
    alias: str
    circuit: int
    circuit_alias: str
    circuit_id: int
    circuit_agent_id: str
    circuit_target_alias: str
    plugin: str
    version: str
    tool: str
    source: PluginSourceInfo
    label: str
    facing: Facing | SnapshotFacing
    font: Data
    color: list[int]
    kind: str
    name: str
    properties: Data
    position: list[int]
    wire_ids: list[int]
    wire_agent_ids: list[str]
    wires: list[WireSnapshot]
    tunnels: list[RoutedTunnel]
    mode: str
    fallback: RouteFallback
    style: RouteStyle
    tunnel_name: str
    waypoints: list[list[int] | dict[Literal["x", "y"], int]]
    trunk: list[list[int]] | dict[Literal["x", "y"], int]
    route_mode: RouteMode
    corner: RouteCorner
    endpoints: list[Endpoint]
    width: int
    height: int
    title: str
    fill: list[int]
    stroke: list[int]
    pin_labels: bool
    ports: list[PortSnapshot] | list[PortPlacement]
    interface_ports: list[InterfacePort]
    bounds: list[list[int]]
    label_bounds: list[list[int]] | None
    visual_bounds: list[list[int]]
    moved_components: int | list[MovedComponent]
    cleared_wires: int
    nets: list[RouteOutcome] | list[list[Endpoint]]
    pinned: list[ItemSelector]
    origin: list[int]
    column_gap: int
    row_gap: int
    place_single_fanout_constants: bool
    clear_wires: bool
    policy: RoutingOptions | AuthoringOptions
    summary: RouteSummary
    new_circuit_id: int
    new_circuit_agent_id: str
    instance_id: int
    instance_alias: str
    instance_agent_id: str
    boundary_pins: list[BoundaryPin]
    components: list[ItemSelector]
    groups: list[GroupSelection]
    name_prefix: str
    extracted: list[ExtractedGroup]
    before: _Counts
    after: _Counts


class PatchResult(TypedDict):
    """One change per operation. A dry run reports the same plan without applying it."""

    session_id: str
    source_sha256: str | None
    dry_run: bool
    changed: bool
    changes: list[PatchChange]


class RenderResult(TypedDict):
    """Published PNG, its pixel dimensions and the captured circuit and clock."""

    path: str
    sha256: str
    bytes: int
    width: int
    height: int
    circuit_id: int
    circuit_name: str
    simulated: bool
    ticks: int


class SaveResult(TypedDict):
    """New disk baseline and optional backup of the replaced revision."""

    session_id: str
    path: str
    saved: bool
    source_sha256: str
    backup_path: str | None


class ConvertResult(TypedDict):
    """Independent destination and digest. The original session keeps its binding."""

    session_id: str
    path: str
    format: Literal["lrs", "circ"]
    sha256: str


class SignalTarget(TypedDict, total=False):
    """Choose one of id, agent_id or label plus an optional instance path and port index."""

    id: int
    agent_id: str
    label: str
    port: int
    path: Sequence[Selector]


Watch: TypeAlias = Selector | SignalTarget
Vector: TypeAlias = Mapping[str, int | str]
Tone: TypeAlias = Literal["width_mismatch", "unknown", "error", "bus", "high", "low"]


class Condition(TypedDict, total=False):
    """One predicate or a nonempty all/any group, up to eight levels and 64 leaves."""

    target: Watch
    op: Literal[
        "eq",
        "ne",
        "lt",
        "le",
        "gt",
        "ge",
        "has_x",
        "has_e",
        "is_known",
        "changed",
        "rising",
        "falling",
    ]
    value: int | str
    all: Sequence[Condition]
    any: Sequence[Condition]


class VcdConfig(TypedDict, total=False):
    """Choose a new .vcd output, optional signals instead of watch, and 1–100000 samples."""

    output: File
    signals: Sequence[Watch]
    max_samples: int


class VcdResult(TypedDict):
    """Written waveform path, signal count, sample count and byte length."""

    path: str
    signals: int
    samples: int
    bytes: int


class SignalValue(TypedDict):
    """Four-state value. Number is None when any bit is X or E."""

    bits: int
    binary: str
    number: int | None


class InstanceInfo(TypedDict):
    """Component identity within one path segment."""

    id: int
    agent_id: str
    label: str
    kind: str


class ScopedCircuit(CircuitInfo):
    """The resolved definition at a simulation instance path."""

    agent_id: str


class _ScopedComponent(InstanceInfo):
    """Resolved identity including the full path from the simulation root."""

    path: list[InstanceInfo]
    circuit: ScopedCircuit


class _Stored(TypedDict, total=False):
    """Optional stored state of a sequential component."""

    stored: SignalValue


class WatchEntry(_ScopedComponent, SignalValue, _Stored):
    """One watched terminal with resolved identity, numeric index and flattened value."""

    port: int
    tone: Tone


class Reading(TypedDict):
    """Pin, probe or input state. An unavailable signal has no value."""

    id: int
    label: str
    value: SignalValue | None
    tone: Tone


class PortState(TypedDict):
    """One sampled component port with a display tone."""

    index: int
    value: SignalValue
    tone: Tone


class ComponentState(Reading):
    """Observed value and individual terminals of one runtime component."""

    kind: str
    ports: list[PortState]


class WireState(TypedDict):
    """Signal and width mismatch flag on a normalized wire segment."""

    id: int
    width_mismatch: bool
    value: SignalValue | None
    tone: Tone


class RuntimeDiagnostic(TypedDict, total=False):
    """Propagation problem with affected IDs and optional plugin error context."""

    problem: str
    components: list[int]
    wires: list[int]
    instance_path: list[int]
    message: str


class PluginStatus(TypedDict, total=False):
    """Loaded dependency path or missing dependency error for an id and version."""

    id: str
    version: str
    status: Literal["loaded", "missing"]
    path: str
    error: str


class _Runtime(TypedDict):
    """Root and counters shared by snapshots, runs and checkpoint operations."""

    session_id: str
    root: CircuitInfo
    enabled: bool
    limited: bool
    steps: int
    ticks: int
    pending_count: int


class _Projection(_Runtime):
    """Runtime diagnostics and document main, which can differ from root."""

    main: int
    diagnostics: list[RuntimeDiagnostic]


class _Readings(TypedDict, total=False):
    """Compact watch requests replace pins and probes with ordered watch entries."""

    pins: list[Reading]
    probes: list[Reading]
    watch: list[WatchEntry]


class SimStateResult(_Projection, _Readings, total=False):
    """Full state includes components and wires. With watch, read watch entries in order."""

    path: list[InstanceInfo]
    circuit: ScopedCircuit
    inputs: list[Reading]
    components: list[ComponentState]
    wires: list[WireState]
    error: str | None
    failure: str | None
    plugins: list[PluginStatus]


class SimOpenResult(SimStateResult):
    """Initial state. A false created flag means an existing runtime was retained."""

    opened: bool
    created: bool


class _Reason(TypedDict, total=False):
    """Optional reason for a control outcome."""

    reason: str


class ControlResult(_Reason):
    """Whether a stimulus changed the runtime, plus its full resulting state."""

    session_id: str
    action: str
    changed: bool
    state: SimStateResult


class _Checkpoint(_Runtime):
    """Settled execution summary associated with a local checkpoint handle."""

    checkpoint_id: str
    root_name: str
    failure: str | None


class _Label(TypedDict, total=False):
    """Optional caller-supplied checkpoint description."""

    label: str


class CheckpointResult(_Checkpoint, _Label):
    """Use checkpoint_id to restore or fork. Bytes estimates retained state size."""

    bytes: int
    checkpoints: int


class RestoreResult(_Checkpoint):
    """Runtime counters restored from checkpoint_id in the same session."""

    restored: bool


class TraceSample(TypedDict):
    """Settled tick and binary values in watch order."""

    tick: int
    values: list[str]


class _RunExtras(TypedDict, total=False):
    """Run options can add sampled values, a full state and waveform metadata."""

    trace: list[TraceSample]
    state: SimStateResult
    vcd: VcdResult


class SimRunResult(_Projection, _Readings, _RunExtras):
    """Compact final state, run duration in ticks and the condition that stopped execution."""

    failure: str | None
    path: list[InstanceInfo]
    circuit: ScopedCircuit
    ticks_advanced: int
    stop_reason: Literal["propagation_limit", "condition_matched", "tick_limit"]
    matched_condition: Condition | None


class TestWatch(TypedDict):
    """Final signal readings of an isolated test."""

    signals: list[WatchEntry]


class TestFailure(TypedDict):
    """First mismatching assertion, zero-based step, observed value and recent samples."""

    step_index: int
    tick: int
    assertion: Data
    target: Watch
    message: str
    expected: int | str | list[int]
    actual: SignalValue | list[int]
    recent_trace: list[TraceSample]


class SimTestResult(TypedDict):
    """Inspect passed and failure separately from protocol success."""

    passed: bool
    assertions_passed: int
    assertions_total: int
    ticks: int
    steps: int
    failure: TestFailure | None
    root: CircuitInfo
    watch: TestWatch
    vcd: VcdResult | None


class ErrorInfo(TypedDict):
    """Machine-readable failure, human message and operation-specific details."""

    code: str
    message: str
    details: Data


class _Case(TypedDict):
    """Position and status are present even for skipped cases."""

    index: int
    status: Literal["passed", "failed", "error", "skipped"]
    passed: bool


class CaseResult(_Case, total=False):
    """One batch entry with either test results, a tool error or skipped status."""

    name: str
    error: ErrorInfo
    assertions_passed: int
    assertions_total: int
    ticks: int
    steps: int
    failure: TestFailure | None
    root: CircuitInfo
    watch: TestWatch
    vcd: VcdResult | None


class SimBatchResult(TypedDict):
    """Ordered cases and outcome counts, independent of worker completion order."""

    session_id: str
    jobs: int
    total: int
    passed: bool
    passed_count: int
    failed_count: int
    error_count: int
    skipped_count: int
    cases: list[CaseResult]


class TruthRow(TypedDict):
    """Input words or patterns and per-output four-state values for one vector."""

    inputs: dict[str, int | str]
    outputs: dict[str, SignalValue]


class _Verification(TypedDict):
    """Combinational input dimensions and actual vector count."""

    session_id: str
    engine: Literal["bitslice64"]
    total_input_bits: int
    free_input_bits: int
    evaluated_vectors: int


class _Probes(TypedDict, total=False):
    """Probe columns used when there are no output Pins."""

    output_probes: list[PinInfo]


class TruthTableResult(_Verification, _Probes):
    """Ordered combinational rows with input and output column metadata."""

    circuit: CircuitInfo
    input_pins: list[PinInfo]
    output_pins: list[PinInfo]
    rows: list[TruthRow]


class Counterexample(TypedDict):
    """First differing vector with both output maps and mismatched names."""

    inputs: dict[str, int | str]
    outputs_a: dict[str, SignalValue]
    outputs_b: dict[str, SignalValue]
    differing_outputs: list[str]


class _Difference(TypedDict, total=False):
    """A failed equivalence check provides a replayable counterexample."""

    counterexample: Counterexample


class ComparedCircuit(CircuitInfo, total=False):
    """Comparison target with path when another project supplied the definition."""

    path: str


class EquivalenceResult(_Verification, _Difference):
    """Check proof to distinguish exhaustive binary coverage from deterministic sampling."""

    circuit_a: CircuitInfo
    circuit_b: ComparedCircuit
    equivalent: bool
    proof: Literal["exhaustive", "sampled", "counterexample"]
    elapsed_ms: float


class NonzeroRange(TypedDict):
    """Half-open extent and total nonzero word count. Empty memory has null endpoints."""

    start: int | None
    end_exclusive: int | None
    count: int


class MemoryReadResult(_ScopedComponent):
    """RAM or ROM slice in numeric and hexadecimal form, plus whole-memory usage."""

    session_id: str
    address_bits: int
    data_bits: int
    address: int
    count: int
    words: list[int]
    hex: list[str]
    nonzero: NonzeroRange


class MemoryWriteResult(_ScopedComponent):
    """Modified RAM instance and propagation counters after a runtime edit."""

    session_id: str
    enabled: bool
    pending_count: int
    ticks: int
    steps: int


class CliError(Exception):
    """A protocol failure. Inspect details for the operation index or candidates."""

    code: str
    message: str
    details: Data

    def __init__(self, code: str, message: str, details: Data | None = None) -> None:
        """Store a stable code, diagnostic message and optional details such as op_index."""
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message
        self.details = details or {}


class RoutingOptions(TypedDict):
    """Serialized routing options, including None for unset thresholds."""

    tunnel_policy: TunnelPolicy
    preset: RoutingPreset
    max_wire_span: int | None
    max_crossings: int | None
    max_fanout_direct: int | None
    congestion_passes: int


class SubcircuitOptions(TypedDict):
    """Serialized partitioning switch and size limits."""

    auto_subcircuits: bool
    max_components_per_sheet: int | None
    max_external_ports: int | None


class AuthoringOptions(TypedDict):
    """Nested routing and partition options sent to auto_partition."""

    routing: RoutingOptions
    subcircuits: SubcircuitOptions


@dataclass
class RoutingPolicy:
    """Batch routing defaults. Never tunnels unless enabled by tunnel_policy.

    Span 100–100000, crossings 0–500, direct fanout 2–64, passes 1–16.
    RoutingPolicy(tunnel_policy="auto", max_wire_span=800) allows long nets
    to use tunnels. The zero_tunnel preset always forces wires."""

    tunnel_policy: TunnelPolicy = "never"
    preset: RoutingPreset = "balanced"
    max_wire_span: int | None = None
    max_crossings: int | None = None
    max_fanout_direct: int | None = None
    congestion_passes: int = 4

    def to_dict(self) -> RoutingOptions:
        """Serialize all policy fields, including unset thresholds, for the host."""
        return {
            "tunnel_policy": self.tunnel_policy,
            "preset": self.preset,
            "max_wire_span": self.max_wire_span,
            "max_crossings": self.max_crossings,
            "max_fanout_direct": self.max_fanout_direct,
            "congestion_passes": self.congestion_passes,
        }

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> RoutingPolicy:
        """Construct from protocol fields. The host validates numeric limits when applying the patch."""
        return cls(**data)


@dataclass
class SubcircuitPolicy:
    """Enable inferred groups with auto_subcircuits or a sheet limit.

    Limit components per child to 16–2000 and external ports to 2–128.
    Automatic grouping defaults to 128 components and 32 ports."""

    auto_subcircuits: bool = False
    max_components_per_sheet: int | None = None
    max_external_ports: int | None = None

    def to_dict(self) -> SubcircuitOptions:
        """Serialize all policy fields, including unset thresholds, for the host."""
        return {
            "auto_subcircuits": self.auto_subcircuits,
            "max_components_per_sheet": self.max_components_per_sheet,
            "max_external_ports": self.max_external_ports,
        }

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> SubcircuitPolicy:
        """Construct from protocol fields. The host validates numeric limits when applying the patch."""
        return cls(**data)


@dataclass
class AuthoringPolicy:
    """Default policies for project.edit(policy=...) and PatchBuilder(policy=...).

    A per-operation policy replaces its corresponding defaults."""

    routing: RoutingPolicy = field(default_factory=RoutingPolicy)
    subcircuits: SubcircuitPolicy = field(default_factory=SubcircuitPolicy)

    def to_dict(self) -> AuthoringOptions:
        """Serialize all policy fields, including unset thresholds, for the host."""
        return {
            "routing": self.routing.to_dict(),
            "subcircuits": self.subcircuits.to_dict(),
        }

    @classmethod
    def from_dict(cls, data: Mapping[str, Any]) -> AuthoringPolicy:
        """Construct from protocol fields. The host validates numeric limits when applying the patch."""
        args = dict(data)
        return cls(
            routing=RoutingPolicy.from_dict(args.pop("routing", {})),
            subcircuits=SubcircuitPolicy.from_dict(args.pop("subcircuits", {})),
            **args,
        )


def _supplied(**fields: Any) -> Data:
    # Protocol v1 distinguishes an omitted argument from explicit JSON null.
    return {key: value for key, value in fields.items() if value is not None}


class Client(AbstractContextManager["Client"]):
    """One CLI process or one authenticated managed connection."""

    _process: subprocess.Popen[bytes] | None
    _reader: IO[bytes] | BufferedRWPair
    _writer: IO[bytes] | BufferedRWPair

    def __init__(
        self,
        binary: File = "slew-cli",
        *,
        root: File | None = None,
        wasm_cache: File | None = None,
        memory_limit_mib: int | None = None,
    ) -> None:
        """Spawn slew-cli serve. Root bounds host paths, wasm_cache selects a private absolute directory and memory_limit_mib accepts 1–16384."""
        command = [str(binary)]
        for flag, value in (
            ("--root", root),
            ("--wasm-cache", wasm_cache),
            ("--memory-limit-mib", memory_limit_mib),
        ):
            if value is not None:
                command.extend((flag, str(value)))
        self._process = subprocess.Popen(
            [*command, "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        assert self._process.stdout is not None and self._process.stdin is not None
        self._reader = self._process.stdout
        self._writer = self._process.stdin

    @classmethod
    def _connect(cls, address: str, token: str) -> Client:
        host, port = address.rsplit(":", 1)
        if host != "127.0.0.1":
            raise CliError("invalid_arguments", "Expected a local CLI bridge.")
        client = cls.__new__(cls)
        client._process = None
        with socket.create_connection((host, int(port))) as connection:
            client._reader = client._writer = connection.makefile("rwb")
        try:
            client._exchange({"auth": token})
        except BaseException:
            client.close()
            raise
        return client

    def __exit__(self, *exc: object) -> None:
        """Close this context on exit and propagate exceptions."""
        self.close()

    def close(self) -> None:
        """Close the bridge or close stdin and reap the owned service process."""
        try:
            self._writer.close()
        finally:
            self._reader.close()
            if self._process is not None:
                try:
                    self._process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    self._process.kill()
                    self._process.wait()

    def _exchange(self, request: Data) -> Data:
        raw = json.dumps(
            request, default=os.fspath, allow_nan=False, separators=(",", ":")
        )
        self._writer.write(raw.encode("utf-8") + b"\n")
        self._writer.flush()
        line = self._reader.readline()
        if not line:
            raise CliError("worker_stopped", "The CLI closed the connection.")
        reply = json.loads(line)
        if not reply["ok"]:
            raise CliError(**reply["error"])
        return cast(Data, reply["data"])

    def call(self, tool: str, **arguments: Any) -> Mapping[str, Any]:
        """Call any tool with its protocol argument names, including explicit nulls."""
        return self._exchange({"tool": tool, "arguments": arguments})

    def component_catalog(self) -> ComponentCatalogResult:
        """List component names, aliases and writable properties without a session."""
        return cast(ComponentCatalogResult, self.call("component_catalog"))

    def plugin_catalog(self, path: File) -> PluginCatalogResult:
        """Read a Wasm manifest, including local tool bounds and sizes."""
        return cast(PluginCatalogResult, self.call("plugin_catalog", path=path))

    def component_geometry(
        self,
        kind: BuiltinKind | str | None = None,
        *,
        properties: Mapping[str, object] | None = None,
        facing: Facing | None = None,
        wasm: File | None = None,
        tool: str | None = None,
    ) -> ComponentGeometry:
        """Measure a built-in kind or a wasm/tool pair before placement. Plugin values are strings."""
        return self._geometry(
            kind=kind, properties=properties, facing=facing, wasm=wasm, tool=tool
        )

    def _geometry(
        self, *, properties: Mapping[str, object] | None, **selectors: object
    ) -> ComponentGeometry:
        arguments = _supplied(**selectors)
        if properties is not None:
            arguments["properties"] = dict(properties)
        # The plugin selector "tool" is also the name of Client.call's first argument.
        return cast(
            ComponentGeometry,
            self._exchange({"tool": "component_geometry", "arguments": arguments}),
        )

    def create(
        self, path: File, main: str | None = None, id_seed: str | None = None
    ) -> Project:
        """Start an unsaved .lrs project in an existing directory with main circuit ID 1.

        Supply id_seed (1–128 characters) for repeatable IDs and save explicitly.
        """
        return Project(
            self,
            cast(
                ProjectInfo,
                self.call(
                    "project_create", path=path, **_supplied(main=main, id_seed=id_seed)
                ),
            ),
        )

    def open(self, path: File) -> Project:
        """Open an existing project. Review info for import warnings before editing."""
        return Project(self, cast(ProjectInfo, self.call("project_open", path=path)))


@dataclass
class Context(AbstractContextManager["Context"]):
    """Managed connection and optional CLI root directory."""

    client: Client
    root: Path | None

    def __exit__(self, *exc: object) -> None:
        """Close this context on exit and propagate exceptions."""
        self.close()

    def close(self) -> None:
        """Release the authenticated managed connection after closing projects."""
        self.client.close()


def connect() -> Context:
    """Authenticate using the current script host environment."""
    env = os.environ
    try:
        address = env["SLEW_CLI_ADDR"]
        token = env["SLEW_CLI_TOKEN"]
    except KeyError as exc:
        raise CliError("unavailable", "Launch with slew-cli run.") from exc
    root = env.get("SLEW_CLI_ROOT")
    return Context(Client._connect(address, token), Path(root) if root else None)


def managed() -> Context:
    """Connect to slew-cli run. Use with managed() as ctx, then ctx.client.create(path)."""
    return connect()


class Project(AbstractContextManager["Project"]):
    """A session. Closing discards unsaved edits. Call save() explicitly."""

    client: Client
    session_id: str
    info: ProjectInfo
    simulation: Simulation

    def __init__(self, client: Client, info: ProjectInfo) -> None:
        """Attach a handle to a session returned by Client.create, Client.open or Simulation.fork."""
        self.client = client
        self.info = info
        self.session_id = info["session_id"]
        self.simulation = Simulation(self)
        self._closed = False

    def __exit__(self, *exc: object) -> None:
        """Close this context on exit and propagate exceptions."""
        self.close()

    def close(self) -> None:
        """Release the session and discard unsaved changes. Repeated closes are harmless."""
        if not self._closed:
            self.call("project_close")
            self._closed = True

    def call(self, tool: str, **arguments: Any) -> Mapping[str, Any]:
        """Invoke a raw session tool, injecting this session ID and returning envelope data."""
        return self.client.call(tool, session=self.session_id, **arguments)

    def component_geometry(
        self,
        kind: BuiltinKind | str | None = None,
        *,
        circuit: Selector | None = None,
        properties: Mapping[str, object] | None = None,
        facing: Facing | None = None,
        wasm: File | None = None,
        tool: str | None = None,
    ) -> ComponentGeometry:
        """Measure a built-in, a Wasm tool or the current symbol of a circuit by ID or name."""
        return self.client._geometry(
            session=self.session_id if circuit is not None else None,
            circuit=circuit,
            kind=kind,
            properties=properties,
            facing=facing,
            wasm=wasm,
            tool=tool,
        )

    def snapshot(self) -> ProjectSnapshot:
        """Read definitions, port names, bounds and source metadata for the current in-memory document."""
        return cast(ProjectSnapshot, self.call("project_snapshot"))

    def netlist(self, circuit: Selector | None = None) -> NetlistResult:
        """Read logical nets for all definitions or one selected by ID or name."""
        return cast(
            NetlistResult, self.call("project_netlist", **_supplied(circuit=circuit))
        )

    def metrics(self, circuit: Selector | None = None) -> MetricsResult:
        """Measure wiring and inspect layout for one circuit or all definitions."""
        return cast(
            MetricsResult, self.call("project_metrics", **_supplied(circuit=circuit))
        )

    def check(self, circuit: Selector | None = None) -> CheckResult:
        """Read electrical diagnostics. Check result["ok"] for circuit errors."""
        return cast(
            CheckResult, self.call("project_check", **_supplied(circuit=circuit))
        )

    def render(
        self,
        output: File,
        *,
        circuit: Selector | None = None,
        appearance: bool = False,
        theme: ThemeMode = "light",
        scheme: ColorScheme = "default",
        language: Language = "en",
        scale: float = 1.0,
        zoom: float | None = None,
        width: int | None = None,
        height: int | None = None,
        padding: float = 40.0,
        show_grid: bool = True,
        viewport: tuple[float, float, float, float] | None = None,
        include_simulation: bool | None = None,
        instance_path: Sequence[Selector] = (),
        force: bool = False,
    ) -> RenderResult:
        """Write the in-memory circuit or symbol to a PNG. Set force to replace a file.

        An open simulation is included by default, without advancing it. Select a
        child with instance_path. Use zoom as a factor (1.5 for 150%) and viewport
        as (x, y, width, height) in zoomed logical points. Output sizes are pixels.
        """
        return cast(
            RenderResult,
            self.call(
                "project_render",
                output=output,
                appearance=appearance,
                theme=theme,
                scheme=scheme,
                language=language,
                scale=scale,
                padding=padding,
                show_grid=show_grid,
                instance_path=instance_path,
                force=force,
                **_supplied(
                    circuit=circuit,
                    zoom=zoom,
                    width=width,
                    height=height,
                    viewport=viewport,
                    include_simulation=include_simulation,
                ),
            ),
        )

    def edit(
        self,
        dry_run: bool = False,
        expected_sha256: str | None = None,
        *,
        policy: AuthoringPolicy | None = None,
    ) -> EditBatch:
        """Collect one atomic patch. Use 'with project.edit() as batch' and inspect batch.result afterward.

        Exceptions discard pending operations. dry_run previews without changing the session.
        """
        return EditBatch(self, dry_run, expected_sha256, policy=policy)

    def patch(
        self,
        ops: PatchBuilder | Sequence[Data],
        dry_run: bool = False,
        expected_sha256: str | None = None,
    ) -> PatchResult:
        """Preview or commit an atomic batch. Applied edits invalidate simulation."""
        return cast(
            PatchResult,
            self.call(
                "project_patch",
                ops=ops.ops if isinstance(ops, PatchBuilder) else ops,
                dry_run=dry_run,
                **_supplied(expected_sha256=expected_sha256),
            ),
        )

    def save(
        self, expected_sha256: str | None = None, backup: bool = True
    ) -> SaveResult:
        """Publish to the bound path with a revision check and optional one-generation backup. Returns source_sha256."""
        return cast(
            SaveResult,
            self.call(
                "project_save",
                backup=backup,
                **_supplied(expected_sha256=expected_sha256),
            ),
        )

    def convert(
        self,
        output: File,
        expected_output_sha256: str | None = None,
        backup: bool = True,
    ) -> ConvertResult:
        """Write a separate copy while keeping the current session binding."""
        return cast(
            ConvertResult,
            self.call(
                "project_convert",
                output=output,
                backup=backup,
                **_supplied(expected_output_sha256=expected_output_sha256),
            ),
        )


@dataclass(frozen=True)
class ViaX:
    """Vertical routing corridor at world coordinate x."""

    x: int


@dataclass(frozen=True)
class ViaY:
    """Horizontal routing corridor at world coordinate y."""

    y: int


Waypoint: TypeAlias = Point | ViaX | ViaY
Trunk: TypeAlias = ViaX | ViaY | Sequence[Point]


def via_x(x: int) -> ViaX:
    """Select a vertical corridor at x for a waypoint or a shared trunk."""
    return ViaX(x)


def via_y(y: int) -> ViaY:
    """Select a horizontal corridor at y for a waypoint or a shared trunk."""
    return ViaY(y)


def _guide_fields(
    waypoints: Sequence[Waypoint] | None,
    trunk: Trunk | None,
    route_mode: RouteMode | None,
    corner: RouteCorner | None,
) -> Data:
    if isinstance(trunk, (ViaX, ViaY)):
        spine = asdict(trunk)
    else:
        spine = None if trunk is None else [list(point) for point in trunk]
    return _supplied(
        trunk=spine,
        waypoints=None
        if waypoints is None
        else [
            asdict(item) if isinstance(item, (ViaX, ViaY)) else list(item)
            for item in waypoints
        ],
        route_mode=route_mode,
        corner=corner,
    )


class PatchBuilder:
    """Build a single atomic batch. A string circuit is a batch-local alias.

    Use endpoint dictionaries such as {"alias": "a", "port": "io"}.
    Pass an AuthoringPolicy with congested or auto routing to allow
    tunnel fallback on automatic routes. Guided paths always require wires.
    """

    ops: list[Data]
    fallback: RouteFallback

    def __init__(
        self, circuit: Selector = 1, *, policy: AuthoringPolicy | None = None
    ) -> None:
        """Choose the default owner (ID 1 or an alias) and optional policy for subsequent edits."""
        self.ops = []
        self._circuit = circuit
        self._aliases: set[str] = set()
        self._policy = policy
        self.fallback = "error"
        if (
            policy
            and policy.routing.preset != "zero_tunnel"
            and policy.routing.tunnel_policy in ("congested", "auto")
        ):
            self.fallback = "tunnel"

    def _alias(self) -> str:
        index = len(self.ops)
        while f"_item_{index}" in self._aliases:
            index += 1
        return f"_item_{index}"

    def _add(
        self, op: str, circuit: Selector | None = None, **fields: Any
    ) -> PatchBuilder:
        owner = self._circuit if circuit is None else circuit
        if op != "add_circuit":
            fields["circuit_alias" if isinstance(owner, str) else "circuit"] = owner
        if (
            op in ("connect_ports", "connect_net", "extract_subcircuit")
            and fields.get("fallback") is None
        ):
            fields["fallback"] = self.fallback
        for binding in (fields, *(fields.get("groups") or ())):
            for key in ("alias", "instance_alias"):
                if isinstance(alias := binding.get(key), str):
                    self._aliases.add(alias)
        self.ops.append({"op": op, **_supplied(**fields)})
        return self

    def add_circuit(self, name: str, alias: str | None = None) -> PatchBuilder:
        """Add a named definition. Bind alias for subsequent operations in this batch."""
        return self._add("add_circuit", name=name, alias=alias)

    def add_component(
        self,
        kind: BuiltinKind | str,
        position: Point,
        *,
        alias: str | None = None,
        properties: Data | None = None,
        circuit: Selector | None = None,
        **target: Any,
    ) -> PatchBuilder:
        """Place a built-in with protocol properties. A Subcircuit also needs a circuit target."""
        return self._add(
            "add_component",
            circuit,
            kind=kind,
            position=position,
            alias=alias,
            properties=properties,
            **target,
        )

    def add_plugin(
        self,
        tool: str,
        position: Point,
        *,
        source: Data | None = None,
        alias: str | None = None,
        circuit: Selector | None = None,
        **fields: Any,
    ) -> PatchBuilder:
        """Place a Wasm tool by source or recorded plugin and version with string properties."""
        return self._add(
            "add_plugin",
            circuit,
            tool=tool,
            position=position,
            source=source,
            alias=alias,
            **fields,
        )

    def set_appearance(
        self, circuit: Selector | None = None, **layout: Any
    ) -> PatchBuilder:
        """Set a grid-aligned symbol using width, height, title, colors and Pin placements."""
        return self._add("set_appearance", circuit, **layout)

    def reset_appearance(self, circuit: Selector | None = None) -> PatchBuilder:
        """Restore the default symbol while preserving parent wire coordinates."""
        return self._add("reset_appearance", circuit)

    def connect_ports(
        self,
        source: Data,
        target: Data,
        *,
        circuit: Selector | None = None,
        fallback: RouteFallback | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        route_mode: RouteMode | None = None,
        corner: RouteCorner | None = None,
        **options: Any,
    ) -> PatchBuilder:
        """Connect two endpoint mappings via waypoints or a trunk. Returns this builder."""
        return self._add(
            "connect_ports",
            circuit,
            **{"from": source, "to": target},
            fallback=fallback,
            **_guide_fields(waypoints, trunk, route_mode, corner),
            **options,
        )

    def connect_net(
        self,
        endpoints: Sequence[Data],
        *,
        circuit: Selector | None = None,
        fallback: RouteFallback | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        route_mode: RouteMode | None = None,
        corner: RouteCorner | None = None,
        **options: Any,
    ) -> PatchBuilder:
        """Route 2–64 endpoints along an optional trunk. Waypoints require two endpoints."""
        return self._add(
            "connect_net",
            circuit,
            endpoints=endpoints,
            fallback=fallback,
            **_guide_fields(waypoints, trunk, route_mode, corner),
            **options,
        )

    def layout_circuit(
        self,
        circuit: Selector,
        nets: Sequence[Sequence[Data]] | None = None,
        *,
        pinned: Sequence[Data] | None = None,
        origin: Point | None = None,
        column_gap: int | None = None,
        row_gap: int | None = None,
        place_single_fanout_constants: bool | None = None,
        clear_wires: bool | None = None,
    ) -> PatchBuilder:
        """Place components using explicit endpoint lists or current connectivity."""
        return self._add(
            "layout_circuit",
            circuit,
            nets=nets,
            pinned=pinned,
            origin=origin,
            column_gap=column_gap,
            row_gap=row_gap,
            place_single_fanout_constants=place_single_fanout_constants,
            clear_wires=clear_wires,
        )

    def route_nets(
        self,
        circuit: Selector,
        nets: Sequence[Data],
        policy: RoutingPolicy | RoutingOptions | Data | None = None,
    ) -> PatchBuilder:
        """Route a batch using the bound routing policy unless overridden."""
        if policy is None and self._policy is not None:
            policy = self._policy.routing
        return self._add(
            "route_nets",
            circuit,
            nets=nets,
            policy=policy.to_dict() if isinstance(policy, RoutingPolicy) else policy,
        )

    def auto_partition(
        self,
        circuit: Selector,
        groups: Sequence[Data] | None = None,
        policy: AuthoringPolicy | AuthoringOptions | Data | None = None,
        name_prefix: str | None = None,
    ) -> PatchBuilder:
        """Extract explicit groups or infer connected groups under the policy."""
        if policy is None:
            policy = self._policy
        return self._add(
            "auto_partition",
            circuit,
            groups=groups,
            policy=policy.to_dict() if isinstance(policy, AuthoringPolicy) else policy,
            name_prefix=name_prefix,
        )

    def extract_subcircuit(
        self,
        name: str,
        components: Sequence[Data],
        *,
        alias: str | None = None,
        instance_alias: str | None = None,
        circuit: Selector | None = None,
        fallback: RouteFallback | None = None,
        position: Point | None = None,
    ) -> PatchBuilder:
        """Move selected components to a child and reconnect the replacement instance."""
        return self._add(
            "extract_subcircuit",
            circuit,
            name=name,
            components=components,
            alias=alias,
            instance_alias=instance_alias,
            position=position,
            fallback=fallback,
        )

    def set_property(
        self,
        key: str,
        value: Any,
        *,
        circuit: Selector | None = None,
        **target: Any,
    ) -> PatchBuilder:
        """Target a component by id, agent_id or alias."""
        return self._add("update_component", circuit, properties={key: value}, **target)

    def remove_component(
        self, *, circuit: Selector | None = None, **target: Any
    ) -> PatchBuilder:
        """Remove the component identified by id, agent_id or batch alias."""
        return self._add("remove_component", circuit, **target)

    def add_wire(
        self, start: Point, end: Point, circuit: Selector | None = None
    ) -> PatchBuilder:
        """Add an orthogonal segment. The final patch normalizes touching segments."""
        return self._add("add_wire", circuit, **{"from": start, "to": end})

    def remove_wire(
        self, *, circuit: Selector | None = None, **target: Any
    ) -> PatchBuilder:
        """Remove a wire by id or agent_id in the chosen definition."""
        return self._add("remove_wire", circuit, **target)


@dataclass(frozen=True)
class LayoutConfig:
    """Place logic on a 10-unit grid. Both gaps accept multiples of 10 from 20 to 1000.

    Existing routes require clear_wires=True. Reuse the logical nets for routing.
    """

    origin: Point = (40, 40)
    column_gap: int = 100
    row_gap: int = 60
    place_single_fanout_constants: bool = True
    clear_wires: bool = False


@dataclass(frozen=True)
class ComponentRef:
    """A batch-local component. Index by port name or number, e.g. adder["A"] or pin[0]."""

    circuit: CircuitBuilder
    selector: Selector

    def __getitem__(self, port: Selector) -> PortRef:
        """Select a zero-based port or a snapshot name (exact match first) without an RPC."""
        return PortRef(self, port)


@dataclass(frozen=True)
class PortRef:
    """Logical endpoint, resolved by the host after earlier edits in this batch."""

    component: ComponentRef
    port: Selector


@dataclass(frozen=True)
class AppearancePort:
    """Bind a Pin to a side with optional offset, or to a position on the symbol edge.

    Use multiples of 10 from 0 to 2000, e.g. AppearancePort(pin, "west", 20).
    """

    pin: ComponentRef
    side: Facing | None = None
    offset: int | None = None
    position: Point | None = None


@dataclass(frozen=True)
class NetSpec:
    """Group 2–64 endpoints with optional tunnel name and route style.

    Use trunk=via_x(80), trunk=via_y(40) or a polyline of 2–32 grid points
    to pin a shared wire before automatic routing. A two-port net can use
    waypoints instead. Both guides accept route_mode and corner.
    """

    endpoints: Sequence[PortRef]
    name: str | None = None
    style: RouteStyle | None = None
    waypoints: Sequence[Waypoint] | None = None
    route_mode: RouteMode | None = None
    corner: RouteCorner | None = None
    trunk: Trunk | None = None


Net: TypeAlias = NetSpec | Sequence[PortRef]


@dataclass(frozen=True)
class PartitionGroup:
    """Extract disjoint components into a child. Aliases bind the definition and instance."""

    name: str
    components: Sequence[ComponentRef]
    alias: str | None = None
    instance_alias: str | None = None
    position: Point | None = None


class _Source(TypedDict):
    """Wasm manifest identity and module path relative to the project."""

    plugin: str
    version: str
    path: File


class PluginSource(_Source, total=False):
    """New dependency with optional absolute fallback for a moved project."""

    fallback: File


class EditBatch(AbstractContextManager["EditBatch"]):
    """Collect edits across sheets and send one atomic patch on successful context exit.

    Use batch.patch for low-level PatchBuilder operations in the same transaction.
    result stays None if the body raises or the host rejects the patch.
    """

    patch: PatchBuilder
    result: PatchResult | None

    def __init__(
        self,
        project: Project,
        dry_run: bool = False,
        expected_sha256: str | None = None,
        *,
        policy: AuthoringPolicy | None = None,
    ) -> None:
        """Bind an unsent patch to project with optional revision guard and policy defaults."""
        self._project = project
        self._dry_run = dry_run
        self._expected = expected_sha256
        self.patch = PatchBuilder(policy=policy)
        self.result = None

    def __exit__(self, exc_type: object, exc: object, traceback: object) -> None:
        """Submit once on clean exit. Propagate Python and host errors to the caller."""
        if exc_type is None:
            self.result = self._project.patch(self.patch, self._dry_run, self._expected)

    def circuit(self, selector_or_alias: Selector) -> CircuitBuilder:
        """Select a numeric circuit ID or an earlier alias, e.g. batch.circuit(1)."""
        return CircuitBuilder(self.patch, selector_or_alias)

    def add_circuit(self, name: str, alias: str | None = None) -> CircuitBuilder:
        """Create a definition and return its editor. Pass it directly to add_subcircuit."""
        if alias is None:
            alias = self.patch._alias()
        self.patch.add_circuit(name, alias)
        return self.circuit(alias)


class CircuitBuilder:
    """One definition in an atomic patch. Add components, lay out, then route the same nets."""

    selector: Selector

    def __init__(self, patch: PatchBuilder, selector: Selector) -> None:
        """Bind a low-level patch to a circuit ID or local alias. Usually use batch.circuit."""
        self._patch = patch
        self.selector = selector

    def component(self, selector: Selector) -> ComponentRef:
        """Reference an existing numeric ID or batch alias, e.g. circuit.component(3)[0]."""
        return ComponentRef(self, selector)

    def _target(self, ref: ComponentRef) -> Data:
        if (
            ref.circuit._patch is not self._patch
            or ref.circuit.selector != self.selector
        ):
            raise ValueError("Component belongs to another circuit or patch.")
        return {"id" if isinstance(ref.selector, int) else "alias": ref.selector}

    def _endpoint(self, ref: PortRef) -> Data:
        return {**self._target(ref.component), "port": ref.port}

    def _endpoints(self, net: Net) -> list[Data]:
        ports = net.endpoints if isinstance(net, NetSpec) else net
        return [self._endpoint(port) for port in ports]

    def _add(
        self, kind: str, at: Point, alias: str | None, properties: Data, **target: Any
    ) -> ComponentRef:
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_component(
            kind,
            at,
            alias=alias,
            circuit=self.selector,
            properties=properties,
            **target,
        )
        return self.component(alias)

    def add(
        self,
        kind: BuiltinKind | str,
        at: Point,
        *,
        label: str | None = None,
        bits: int | None = None,
        facing: Facing | None = None,
        output: bool | None = None,
        value: int | None = None,
        props: Mapping[str, object] | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Place a component at (x, y) within ±1000000. Explicit keywords override props.

        Use add("Pin", (40, 40), bits=8, label="A"). The host validates kind-specific
        properties, including widths (usually 1–32) and Constant values.
        """
        properties = dict(props or {})
        properties.update(
            _supplied(label=label, bits=bits, facing=facing, output=output, value=value)
        )
        return self._add(kind, at, alias, properties)

    def add_subcircuit(
        self,
        target: CircuitBuilder | Selector,
        at: Point,
        *,
        label: str | None = None,
        facing: Facing | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Instantiate a child by builder, numeric ID or batch alias. Unique Pin labels become port names."""
        if isinstance(target, CircuitBuilder):
            if target._patch is not self._patch:
                raise ValueError("Child definition belongs to another patch.")
            target = target.selector
        key = "circuit_id" if isinstance(target, int) else "circuit_target_alias"
        return self._add(
            "Subcircuit",
            at,
            alias,
            _supplied(label=label, facing=facing),
            **{key: target},
        )

    def add_plugin(
        self,
        plugin: PluginSource | PluginSourceInfo | str,
        tool: str,
        at: Point,
        *,
        label: str | None = None,
        props: Mapping[str, str] | None = None,
        alias: str | None = None,
        version: str | None = None,
    ) -> ComponentRef:
        """Place a Wasm tool using a source mapping or recorded plugin ID plus version.

        Supply string properties, e.g. props={"capacity": "8"}. The label is a document field.
        """
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_plugin(
            tool,
            at,
            alias=alias,
            circuit=self.selector,
            label=label,
            properties=dict(props or {}),
            version=version,
            plugin=plugin if isinstance(plugin, str) else None,
            source=None if isinstance(plugin, str) else dict(plugin),
        )
        return self.component(alias)

    def add_wire(self, start: Point, end: Point) -> None:
        """Add one raw orthogonal segment without routing or obstacle checks."""
        self._patch.add_wire(start, end, circuit=self.selector)

    def add_polyline(
        self, points: Sequence[Point], *, corner: RouteCorner = "hv"
    ) -> None:
        """Join at least two points with raw wires. Use hv or vh for elbows. Skip repeats."""
        if len(points) < 2:
            raise ValueError("A polyline requires at least two points.")
        if corner not in ("hv", "vh"):
            raise ValueError("A polyline corner must be 'hv' or 'vh'.")
        for (x, y), (u, v) in pairwise(points):
            if (x, y) == (u, v):
                continue
            if x == u or y == v:
                self.add_wire((x, y), (u, v))
            else:
                elbow = (u, y) if corner == "hv" else (x, v)
                self.add_wire((x, y), elbow)
                self.add_wire(elbow, (u, v))

    def connect(
        self,
        src: PortRef,
        dst: PortRef,
        *,
        fallback: RouteFallback | None = None,
        style: Literal["auto", "tunnel"] = "auto",
        tunnel_name: str | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        route_mode: RouteMode | None = None,
        corner: RouteCorner | None = None,
    ) -> None:
        """Connect two ports through up to 32 waypoints or along a shared trunk.

        Guided routing can detour and favors the specified initial axis per leg.
        Direct routing enforces hv or vh. Auto tries hv first, then vh if blocked.
        """
        self._patch.connect_ports(
            self._endpoint(src),
            self._endpoint(dst),
            circuit=self.selector,
            fallback=fallback,
            style=style,
            tunnel_name=tunnel_name,
            waypoints=waypoints,
            trunk=trunk,
            route_mode=route_mode,
            corner=corner,
        )

    def connect_net(
        self,
        endpoints: Sequence[PortRef],
        *,
        fallback: RouteFallback | None = None,
        style: Literal["auto", "tunnel"] = "auto",
        tunnel_name: str | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        route_mode: RouteMode | None = None,
        corner: RouteCorner | None = None,
    ) -> None:
        """Connect 2–64 terminals along an optional trunk. Waypoints require two terminals."""
        self._patch.connect_net(
            self._endpoints(endpoints),
            circuit=self.selector,
            fallback=fallback,
            style=style,
            tunnel_name=tunnel_name,
            waypoints=waypoints,
            trunk=trunk,
            route_mode=route_mode,
            corner=corner,
        )

    def set_appearance(
        self,
        *,
        width: int | None = None,
        height: int | None = None,
        title: str | None = None,
        fill: RGB | None = None,
        stroke: RGB | None = None,
        pin_labels: bool | None = None,
        ports: Sequence[AppearancePort] = (),
    ) -> None:
        """Draw a custom symbol before parent routing. Dimensions are multiples of 10 from 20 to 2000.

        Colors are RGB triples (0–255). Unlisted Pins are spaced automatically.
        Existing parent wire coordinates stay fixed.
        """
        placements = [
            _supplied(
                pin=self._target(p.pin),
                side=p.side,
                offset=p.offset,
                position=p.position,
            )
            for p in ports
        ]
        self._patch.set_appearance(
            self.selector,
            width=width,
            height=height,
            title=title,
            fill=fill,
            stroke=stroke,
            pin_labels=pin_labels,
            ports=placements,
        )

    def layout(
        self,
        nets: Sequence[Net] | None = None,
        pinned: Sequence[ComponentRef] | None = None,
        config: LayoutConfig = LayoutConfig(),
    ) -> None:
        """Place components from logical nets or current connectivity. Pinned bodies keep their positions."""
        self._patch.layout_circuit(
            self.selector,
            None if nets is None else [self._endpoints(net) for net in nets],
            pinned=None if pinned is None else [self._target(c) for c in pinned],
            **asdict(config),
        )

    def route_nets(
        self, nets: Sequence[Net], policy: RoutingPolicy | None = None
    ) -> None:
        """Route endpoint lists or NetSpecs together. A supplied policy overrides the batch default."""
        requests: list[Data] = []
        for net in nets:
            request: Data = {"endpoints": self._endpoints(net)}
            if isinstance(net, NetSpec):
                request.update(_supplied(name=net.name, style=net.style))
                request.update(
                    _guide_fields(net.waypoints, net.trunk, net.route_mode, net.corner)
                )
            requests.append(request)
        self._patch.route_nets(self.selector, requests, policy)

    def partition(
        self,
        groups: Sequence[PartitionGroup] | None = None,
        policy: AuthoringPolicy | None = None,
        name_prefix: str | None = None,
    ) -> None:
        """Extract explicit groups or infer connected clusters under the selected policy.

        Automatic names start with Block_1 unless name_prefix is supplied.
        """
        selections = (
            None
            if groups is None
            else [
                _supplied(
                    name=g.name,
                    components=[self._target(c) for c in g.components],
                    alias=g.alias,
                    instance_alias=g.instance_alias,
                    position=g.position,
                )
                for g in groups
            ]
        )
        self._patch.auto_partition(self.selector, selections, policy, name_prefix)


class InputStep(TypedDict, total=False):
    """Drive target with value or unknown=True."""

    target: Watch
    value: int
    unknown: bool


class ActionStep(TypedDict, total=False):
    """Invoke a plugin action by target and name with an optional string argument."""

    target: Watch
    action: str
    argument: str


class MemoryStep(TypedDict, total=False):
    """RAM edit or memory assertion at a target and optional address."""

    target: Watch
    address: int
    count: int
    words: Sequence[int | str]
    fill: int | str
    clear: bool
    hex_path: File
    message: str


class RunStep(TypedDict, total=False):
    """Advance ticks, optionally stopping on a condition."""

    ticks: int
    until: Condition


class Assertion(TypedDict, total=False):
    """Test a target against a non-temporal predicate with an optional failure message."""

    target: Watch
    op: Literal["eq", "ne", "lt", "le", "gt", "ge", "has_x", "has_e", "is_known"]
    value: int | str
    message: str


_AssertStep = TypedDict("_AssertStep", {"assert": Assertion}, total=False)


class TestStep(_AssertStep, total=False):
    """Exactly one operation per step, e.g. {"tick": {"count": 2}}."""

    set_input: InputStep
    plugin_action: ActionStep
    memory_write: MemoryStep
    step: Mapping[str, int]
    settle: Mapping[str, object]
    tick: Mapping[str, int]
    run: RunStep
    assert_memory: MemoryStep
    reset: Mapping[str, object]


class _Steps(TypedDict):
    """Every batch case supplies its own ordered operations."""

    steps: Sequence[TestStep]


class TestCase(_Steps, total=False):
    """Named steps for batch(), optionally seeded from a settled checkpoint."""

    name: str
    checkpoint: str
    circuit: Selector
    reset: bool
    auto_settle: bool
    setup: Sequence[TestStep | Data]
    watch: Sequence[Watch]
    vcd: VcdConfig


class Simulation:
    """Session-bound simulation. A committed document change invalidates its runtime and checkpoints."""

    project: Project

    def __init__(self, project: Project) -> None:
        """Bind to a project without opening a runtime. Also available as project.simulation."""
        self.project = project

    def _call(self, operation: str, **arguments: Any) -> Mapping[str, Any]:
        return self.project.call("simulation_" + operation, **_supplied(**arguments))

    def open(self, circuit: Selector | None = None) -> SimOpenResult:
        """Select a root by ID or name. Reopening the same root retains its state."""
        return cast(SimOpenResult, self._call("open", circuit=circuit))

    def checkpoint(self, label: str | None = None) -> CheckpointResult:
        """Save settled state with a label up to 128 characters and return checkpoint_id.

        Each session can retain up to 32 checkpoints totaling at most 64 MiB.
        """
        return cast(CheckpointResult, self._call("checkpoint", label=label))

    def restore(self, checkpoint: str) -> RestoreResult:
        """Restore a local checkpoint ID and return restored clock and propagation counters."""
        return cast(RestoreResult, self._call("restore", checkpoint=checkpoint))

    def fork(self, checkpoint: str | None = None) -> Project:
        """Open an independent session from a checkpoint ID or current settled state.

        Use 'with sim.fork() as branch' to close the new session after use.
        """
        return Project(
            self.project.client,
            cast(ProjectInfo, self._call("fork", checkpoint=checkpoint)),
        )

    def state(
        self,
        watch: Sequence[Watch] | None = None,
        path: Sequence[Selector] | None = None,
    ) -> SimStateResult:
        """Read a full state or compact ordered watch values, e.g. state(watch=["Y"]).

        A path of up to 32 instance selectors starts at the simulation root.
        """
        return cast(SimStateResult, self._call("state", watch=watch, path=path))

    def set_input(
        self,
        value: int | None = None,
        *,
        unknown: bool | None = None,
        id: int | None = None,
        agent_id: str | None = None,
        label: str | None = None,
    ) -> ControlResult:
        """Drive one input by ID, persistent ID or label, e.g. set_input(1, label="A").

        Supply an unsigned value fitting its width or unknown=True for X.
        """
        return cast(
            ControlResult,
            self._call(
                "set_input",
                id=id,
                agent_id=agent_id,
                label=label,
                value=value,
                unknown=unknown,
            ),
        )

    def plugin_action(
        self,
        action: str,
        argument: str = "",
        *,
        id: int | None = None,
        agent_id: str | None = None,
    ) -> ControlResult:
        """Send a declared action and argument to a root plugin instance by ID."""
        return cast(
            ControlResult,
            self._call(
                "plugin_action",
                id=id,
                agent_id=agent_id,
                action=action,
                argument=argument,
            ),
        )

    def settle(self) -> ControlResult:
        """Propagate pending changes to convergence and return the resulting state."""
        return cast(ControlResult, self._call("settle"))

    def step(self) -> ControlResult:
        """Advance one Stable batch and inspect state.pending_count."""
        return cast(ControlResult, self._call("step"))

    def tick(self) -> ControlResult:
        """Advance the clock by one tick and return the resulting state."""
        return cast(ControlResult, self._call("tick"))

    def run(
        self,
        ticks: int | None = None,
        *,
        watch: Sequence[Watch] | None = None,
        until: Condition | None = None,
        path: Sequence[Selector] | None = None,
        sample_every: int | None = None,
        include_state: bool = False,
        vcd: VcdConfig | None = None,
    ) -> SimRunResult:
        """Advance 1–1000000 ticks, or zero with until to check the initial boundary.

        run(6, watch=["Count"], sample_every=2) returns three trace samples.
        Check stop_reason and ticks_advanced for an early stop.
        """
        return cast(
            SimRunResult,
            self._call(
                "run",
                ticks=ticks,
                watch=watch,
                until=until,
                path=path,
                sample_every=sample_every,
                include_state=include_state,
                vcd=vcd,
            ),
        )

    def test(
        self,
        steps: Sequence[TestStep],
        *,
        circuit: Selector | None = None,
        reset: bool | None = None,
        auto_settle: bool | None = None,
        setup: Sequence[TestStep | Data] | None = None,
        watch: Sequence[Watch] | None = None,
        vcd: VcdConfig | None = None,
    ) -> SimTestResult:
        """Run one isolated test. Inspect passed and failure for assertion mismatches."""
        return cast(
            SimTestResult,
            self._call(
                "test",
                steps=steps,
                circuit=circuit,
                reset=reset,
                auto_settle=auto_settle,
                setup=setup,
                watch=watch,
                vcd=vcd,
            ),
        )

    def batch(
        self,
        cases: Sequence[TestCase],
        *,
        jobs: int | None = None,
        circuit: Selector | None = None,
        checkpoint: str | None = None,
        reset: bool | None = None,
        auto_settle: bool | None = None,
        watch: Sequence[Watch] | None = None,
        fail_fast: bool = False,
    ) -> SimBatchResult:
        """Run 1–256 independent cases with 1–64 jobs. Results stay in input order.

        Use checkpoint to share a starting state and fail_fast to skip pending work after failure.
        """
        return cast(
            SimBatchResult,
            self._call(
                "batch",
                cases=cases,
                jobs=jobs,
                circuit=circuit,
                checkpoint=checkpoint,
                reset=reset,
                auto_settle=auto_settle,
                watch=watch,
                fail_fast=fail_fast,
            ),
        )

    def truth_table(
        self,
        circuit: Selector | None = None,
        *,
        fixed_inputs: Vector | None = None,
        vectors: Sequence[Vector] | None = None,
        limit: int | None = None,
    ) -> TruthTableResult:
        """Enumerate binary combinations or evaluate supplied vectors without touching live state.

        The default limit is 1024 rows, maximum 4096. Read rows[i]["outputs"] by column name.
        """
        return cast(
            TruthTableResult,
            self._call(
                "truth_table",
                circuit=circuit,
                fixed_inputs=fixed_inputs,
                vectors=vectors,
                limit=limit,
            ),
        )

    def equivalence(
        self,
        circuit_a: Selector | None = None,
        circuit_b: Selector | None = None,
        other_path: File | None = None,
        *,
        fixed_inputs: Vector | None = None,
        samples: int | None = None,
        seed: int | None = None,
        four_state_corners: bool = True,
    ) -> EquivalenceResult:
        """Compare combinational definitions, optionally against another file.

        Exhaust up to 16 free bits, else sample deterministically (up to 262144 vectors).
        Inspect proof and the first counterexample on a mismatch.
        """
        return cast(
            EquivalenceResult,
            self.project.call(
                "circuit_equivalence",
                **_supplied(
                    circuit_a=circuit_a,
                    circuit_b=circuit_b,
                    other_path=other_path,
                    fixed_inputs=fixed_inputs,
                    samples=samples,
                    seed=seed,
                    four_state_corners=four_state_corners,
                ),
            ),
        )

    def memory_read(
        self,
        address: int | None = None,
        count: int | None = None,
        *,
        id: int | None = None,
        agent_id: str | None = None,
        label: str | None = None,
        path: Sequence[Selector] | None = None,
    ) -> MemoryReadResult:
        """Read 1–4096 RAM or ROM words, by default one at address zero. Returns words and hex."""
        return cast(
            MemoryReadResult,
            self._call(
                "memory_read",
                address=address,
                count=count,
                id=id,
                agent_id=agent_id,
                label=label,
                path=path,
            ),
        )

    def memory_write(
        self,
        words: Sequence[int | str] | None = None,
        *,
        hex_path: File | None = None,
        address: int | None = None,
        count: int | None = None,
        fill: int | str | None = None,
        clear: bool | None = None,
        id: int | None = None,
        agent_id: str | None = None,
        label: str | None = None,
        path: Sequence[Selector] | None = None,
    ) -> MemoryWriteResult:
        """Edit runtime RAM using words, fill plus count, clear=True or a hex image. Document ROM stays fixed."""
        return cast(
            MemoryWriteResult,
            self._call(
                "memory_write",
                words=words,
                hex_path=hex_path,
                address=address,
                count=count,
                fill=fill,
                clear=clear,
                id=id,
                agent_id=agent_id,
                label=label,
                path=path,
            ),
        )

    def reset(self) -> ControlResult:
        """Reset the active simulation and return the resulting state."""
        return cast(ControlResult, self._call("reset"))

    def set_enabled(self, enabled: bool) -> ControlResult:
        """Pause or resume automatic propagation and return the resulting state."""
        return cast(ControlResult, self._call("set_enabled", enabled=enabled))
