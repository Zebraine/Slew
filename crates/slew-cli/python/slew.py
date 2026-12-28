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
from copy import deepcopy
from dataclasses import asdict, dataclass, field, replace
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
SeedDirectionCase: TypeAlias = Literal["lowercase", "display"]
ThemeMode: TypeAlias = Literal["light", "dark"]
ColorScheme: TypeAlias = Literal[
    "default", "ayu", "gruvbox", "nord", "catppuccin", "solarized"
]
Language: TypeAlias = Literal["en", "zh-CN"]
TunnelPolicy: TypeAlias = Literal["never", "global_only", "congested", "auto"]
RoutingPreset: TypeAlias = Literal["compact", "balanced", "low_crossing", "zero_tunnel"]
Intent: TypeAlias = Literal["legacy", "strict"]
WireAction: TypeAlias = Literal["reject", "keep_coordinates", "clear"]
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
    facing: Facing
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


def tool_properties(
    tool: PluginToolMetadata, values: Mapping[str, bool | int | str]
) -> dict[str, str]:
    """Validate supplied semantic values for one catalog tool and encode its wire strings."""
    result: dict[str, str] = {}
    for key, value in values.items():
        schema = tool["property_schema"].get(key)
        if schema is None:
            raise ValueError(f"Unknown property {key!r} on {tool['id']}.")
        kind = tool["properties"][key]["type"]
        if kind == "boolean" and type(value) is bool:
            encoded = "true" if value else "false"
        elif kind == "integer" and type(value) is int:
            if not schema["x-minimum"] <= value <= schema["x-maximum"]:
                raise ValueError(f"{key} is outside the tool's integer range.")
            encoded = str(value)
        elif kind == "choice" and type(value) is str:
            encoded = value
        else:
            raise TypeError(f"{key} expects {kind}, received {value!r}.")
        if "enum" in schema and encoded not in schema["enum"]:
            raise ValueError(f"{key} expects one of {schema['enum']!r}.")
        result[key] = encoded
    return result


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
    label_facing: Facing | Literal["center"]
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
    facing: Facing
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
    up: Facing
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
    facing: Facing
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


class Guard(TypedDict, total=False):
    """Conjunctive checks. Only first publication or conversion accepts a destination digest."""

    revision: int
    source_sha256: str
    destination_sha256: str


class _Live(TypedDict):
    """Session-local document and allocation state."""

    session_id: str
    revision: int
    dirty: bool
    has_baseline: bool


class _Baseline(_Live, total=False):
    """The cached source digest is present only after open or first save."""

    source_sha256: str


class _Session(_Baseline):
    """Shared project binding."""

    path: str


class ProjectInfo(_Session, total=False):
    """Initial session metadata. Forks identify the parent and optional checkpoint."""

    schema: int
    main: int
    partial: bool
    warnings: list[str]
    id_seed: str
    seed_direction_case: SeedDirectionCase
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
    seed_direction_case: SeedDirectionCase


Inspection: TypeAlias = Literal["diff", "check", "netlist", "metrics", "final"]


class ProjectSnapshot(_Session, _Seed):
    """All definitions and sources in memory. Check partial and warnings before editing."""

    schema: int
    main: int
    partial: bool
    warnings: list[str]
    circuits: list[CircuitSnapshot]
    plugin_sources: list[PluginSourceInfo]


class _Location(TypedDict, total=False):
    """Optional net, port and affected bits or conflicting widths."""

    net_id: int
    port: int
    bits: list[int]
    bit_indices: list[int]
    widths: list[int]
    endpoints: list[CheckEndpoint]
    aliases: list[BitWitness]


class CheckEndpoint(TypedDict):
    """Declared port geometry at a diagnostic site or splitter alias."""

    circuit_id: int
    component_id: int
    agent_id: str | None
    label: str
    port_index: int
    port_name: str
    routing_port: str
    position: list[int]
    declared_width: int | None


class DriverWitness(TypedDict):
    """None denotes an opaque output without a release contract."""

    component_id: int
    port_index: int
    source_bit: int
    can_release: bool | None


class BitContact(TypedDict):
    """A local endpoint and bit on the aliased line."""

    component_id: int
    port_index: int
    bit: int


class PullWitness(BitContact):
    """Declared weak pull."""

    value: Literal["zero", "one", "error"]


class BitWitness(TypedDict):
    """Logical alias shared across splitter branches."""

    bit_index: int
    bit_id: int
    drivers: list[DriverWitness]
    sinks: list[BitContact]
    pulls: list[PullWitness]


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


class _CycleEvidence(TypedDict, total=False):
    """Definition-local structural witnesses and exclusions."""

    analysis: str
    cycles: list[Data]
    boundaries: list[Data]
    coverage_gaps: list[Data]


class CheckResult(_CycleEvidence):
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
    wires: list[WireSnapshot]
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


class _CircuitNetlistDetails(TypedDict, total=False):
    """Physical membership scope and per-bit alias groups."""

    scope: Data
    aliases: list[Data]


class CircuitNetlist(_Definition, _CircuitNetlistDetails):
    """Logical connectivity, external Pins, clocks and instantiated children."""

    interface: list[NetPin]
    clocks: list[ClockInfo]
    subcircuits: list[ChildInfo]
    nets: list[NetInfo]


class NetlistResult(TypedDict):
    """One entry per selected definition, without expanding child instances."""

    circuits: list[CircuitNetlist]


class _LongestNetMetricDetails(TypedDict, total=False):
    """Indices into the sheet crossing points."""

    crossing_indices: list[int]


class LongestNetMetric(_LongestNetMetricDetails):
    """Ranked by bounding-box span, then wire length, then ID. Fanout excludes tunnels."""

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


class _CrossingPointDetails(TypedDict, total=False):
    """Optional net and wire pairs in segment order."""

    wire_ids: list[int]
    legs: list[Data]


class CrossingPoint(_CrossingPointDetails):
    """A crossing of distinct logical nets with both segment IDs in increasing order."""

    point: list[int]
    wires: list[int]


class _LayoutDiagnosticsDetails(TypedDict, total=False):
    """Estimated label and wire intersections in world coordinates."""

    label_overlaps: list[Data]
    wire_label_collisions: list[Data]
    labels: Data


class LayoutDiagnostics(_LayoutDiagnosticsDetails):
    """Sorted layout findings in world coordinates for one definition."""

    overlapping_components: list[ComponentOverlap]
    wire_body_collisions: list[WireBodyCollision]
    dangling_wire_ends: list[DanglingWireEnd]
    unconnected_ports: list[UnconnectedPort]
    crossing_points: list[CrossingPoint]


class _CircuitMetricsDetails(TypedDict, total=False):
    """Complete ranked net list when requested."""

    nets: list[LongestNetMetric]


class CircuitMetrics(_Definition, _Geometry, _CircuitMetricsDetails):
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


class HardLimits(TypedDict, total=False):
    """Absolute caps on the final normalized physical net."""

    max_crossings: int
    max_wire_length: int
    max_wire_span: int
    max_fanout_direct: int


class RouteExplanation(TypedDict):
    """Selected search decisions and final net measurements."""

    request_index: int
    trial_index: int
    pass_index: int
    allow_reverse: bool
    name_mode: Literal["automatic", "exact"]
    tunnel_label: str | None
    root: Data
    taps: list[Data]
    guide: Data | None
    costs: Data
    reversed: bool
    tunnel_trigger: str | None
    mode: str
    measured: Data | None
    wire_ids: list[int]
    hard_limits: HardLimits | None


class _Evidence(TypedDict, total=False):
    """Present when explanation or final validation is requested."""

    wire_ids: list[int]
    explanation: RouteExplanation


class RouteOutcome(_Evidence):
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
    generated_components: int
    boundary_pins: list[BoundaryPin]
    slots: list[AppearancePortSnapshot]
    moved_components: list[MovedComponent]
    instance_id: int
    position: list[int]


class ItemSelector(TypedDict, total=False):
    """An echoed patch reference using exactly one local ID, persistent ID, alias or label."""

    id: int
    agent_id: str
    alias: str
    label: str


class Endpoint(ItemSelector):
    """A component selector and its port index or name in an echoed route request."""

    port: Selector


_ConnectedPorts = TypedDict("_ConnectedPorts", {"from": Endpoint, "to": Endpoint})


class PortPlacement(TypedDict, total=False):
    """Echoed Pin binding on a custom subcircuit symbol."""

    pin: ItemSelector
    side: Facing
    offset: int
    position: list[int]


class _BoundaryFields(TypedDict, total=False):
    """Explicit constraints on a generated boundary Pin."""

    label: str
    bits: int
    output: bool
    pin_at: list[int]
    symbol_at: list[int]
    inside_guide: Data
    outside_guide: Data


class BoundarySelection(_BoundaryFields):
    """Echoed selector on the original cut net."""

    endpoint: Endpoint


class _ExtractionFields(TypedDict, total=False):
    """Optional replacement instance binding, cut choices and symbol layout."""

    instance_alias: str
    boundaries: list[BoundarySelection]
    appearance: Data


class _GroupFields(_ExtractionFields, total=False):
    """Optional definition alias and requested position before placement."""

    alias: str
    position: list[int]


class GroupSelection(_GroupFields):
    """Explicit selection supplied to the partitioner before IDs are remapped."""

    name: str
    components: list[ItemSelector]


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


class _ScopeFields(TypedDict, total=False):
    """Optional selectors echoed from the operation."""

    alias: str
    agent_id: str
    circuit_alias: str
    alignment: list[Data] | dict[str, list[Data]]
    owner_agent_id: str


class _OwnedChange(_ScopeFields):
    """Resolved owner of a circuit-local operation."""

    circuit: int


class _Placement(TypedDict):
    """Geometry at insertion time, before subsequent edits."""

    id: int
    agent_id: str
    circuit: int
    position: list[int]
    facing: Facing
    bounds: list[list[int]]
    label_bounds: list[list[int]] | None
    visual_bounds: list[list[int]]
    ports: list[PortSnapshot]


class _PlacementOptions(TypedDict, total=False):
    """Optional bindings for a newly allocated item."""

    alias: str
    circuit_alias: str
    alignment: list[Data] | dict[str, list[Data]]
    owner_agent_id: str
    circuit_id: int
    circuit_agent_id: str
    circuit_target_alias: str


class AddComponentChange(_Placement, _PlacementOptions):
    """Placed built-in or subcircuit instance."""

    op: Literal["add_component"]
    kind: str
    properties: Data


class _PluginFields(TypedDict, total=False):
    """Plugin document fields and dependency identity if supplied."""

    plugin: str
    version: str
    source: PluginSourceInfo
    label: str
    color: list[int]
    font: Data


class AddPluginChange(_Placement, _PlacementOptions, _PluginFields):
    """Placed plugin with raw string properties."""

    op: Literal["add_plugin"]
    tool: str
    properties: dict[str, str]


class UpdatePluginChange(_OwnedChange, _PluginFields):
    """Updated plugin instance."""

    op: Literal["update_plugin"]
    id: int
    properties: dict[str, str]
    facing: Facing


class UpdateComponentChange(_OwnedChange):
    """Updated component properties."""

    op: Literal["update_component"]
    id: int
    properties: Data
    facing: Facing


class MoveChange(_OwnedChange):
    """Requested destination of the moved component."""

    op: Literal["move_component"]
    id: int
    position: list[int]


class RemoveChange(_OwnedChange):
    """Removed local item."""

    op: Literal["remove_wire", "remove_component"]
    id: int


class AddWireChange(_WireEnds, _PlacementOptions):
    """Normalized surviving wire segments."""

    op: Literal["add_wire"]
    circuit: int
    id: int
    agent_id: str
    wire_ids: list[int]
    wire_agent_ids: list[str]


class _AppearanceFields(TypedDict, total=False):
    """Echoed custom package fields."""

    title: str
    width: int
    height: int
    fill: list[int]
    stroke: list[int]
    pin_labels: bool
    ports: list[PortPlacement]
    require_all_pins: bool
    bindings: list[PortPlacement]
    preserve_artwork: bool


class AppearanceChange(_OwnedChange, _AppearanceFields):
    """Updated or restored interface."""

    op: Literal["set_appearance", "reset_appearance", "update_appearance"]
    slots: list[AppearancePortSnapshot]
    parent_contacts: list[Data]
    bounds: list[list[int]]
    interface_ports: list[InterfacePort]


class _LayoutFields(TypedDict, total=False):
    """Placement options supplied by the caller."""

    columns: list[list[ItemSelector]]
    keep_facing: list[ItemSelector]
    origin: list[int]
    column_gap: int
    row_gap: int
    place_single_fanout_constants: bool
    clear_wires: bool
    wire_action: WireAction


class LayoutChange(_OwnedChange, _LayoutFields):
    """Logical order, chosen placements and edit counts."""

    op: Literal["layout_circuit"]
    nets: list[list[Endpoint]]
    pinned: list[ItemSelector]
    ordered_columns: list[list[int]]
    placements: list[PlannedPlacement]
    moved_components: int
    cleared_wires: int


class _Wiring(_OwnedChange):
    """Surviving route geometry."""

    wires: list[WireSnapshot]
    tunnels: list[RoutedTunnel]


class _SinglePolicy(TypedDict, total=False):
    """Per-call routing choices."""

    fallback: RouteFallback
    intent: Intent
    policy: RoutingOptions


class _GuideFields(TypedDict, total=False):
    """Optional routing guide."""

    tunnel_name: str
    waypoints: list[list[int] | dict[Literal["x", "y"], int]]
    trunk: list[list[int]] | dict[Literal["x", "y"], int]
    route_mode: RouteMode
    corner: RouteCorner


class _Connection(_Evidence, _Wiring, _SinglePolicy, _GuideFields):
    """One planned connection."""

    mode: Literal["wire", "tunnel", "already_connected"]
    style: RouteStyle


class ConnectPortsChange(_Connection, _ConnectedPorts):
    """Resolved two-port operation."""

    op: Literal["connect_ports"]


class TapSelection(TypedDict):
    """Echoed tap endpoint and literal or relative point."""

    endpoint: Endpoint
    at: list[int] | Data


class _NetFields(TypedDict, total=False):
    """Optional single-net decisions from the original request."""

    root: Endpoint
    taps: list[TapSelection]
    allow_reverse: bool
    name_mode: Literal["automatic", "exact"]
    hard_limits: HardLimits
    explain: bool


class ConnectNetChange(_Connection, _NetFields):
    """Resolved multi-port operation."""

    op: Literal["connect_net"]
    endpoints: list[Endpoint]


class _Order(TypedDict, total=False):
    """Request indices in the chosen routing order."""

    explain: bool
    order: Literal["request", "optimized"]
    routing_order: list[int]


class RouteNetsChange(_Wiring, _Order):
    """Batch route results in request order."""

    op: Literal["route_nets"]
    nets: list[RouteOutcome]
    policy: RoutingOptions
    summary: RouteSummary


class ExtractChange(_Wiring, _SinglePolicy, _ExtractionFields):
    """Definition, placement and moved component mapping."""

    op: Literal["extract_subcircuit"]
    name: str
    position: list[int]
    new_circuit_id: int
    new_circuit_agent_id: str
    instance_id: int
    instance_agent_id: str
    moved_components: list[MovedComponent]
    boundary_pins: list[BoundaryPin]
    slots: list[AppearancePortSnapshot]
    components: list[ItemSelector]


class _PartitionFields(TypedDict, total=False):
    """Optional group selections or naming prefix."""

    groups: list[GroupSelection]
    name_prefix: str


class PartitionChange(_OwnedChange, _PartitionFields):
    """Partition summary."""

    op: Literal["auto_partition"]
    policy: AuthoringOptions
    extracted: list[ExtractedGroup]
    before: _Counts
    after: _Counts


class AddCircuitChange(_PlacementOptions):
    """Created circuit identity."""

    op: Literal["add_circuit"]
    id: int
    agent_id: str
    name: str


class RenameCircuitChange(_ScopeFields):
    """Renamed definition."""

    op: Literal["rename_circuit"]
    id: int
    name: str


class DefinitionChange(_ScopeFields):
    """Removed definition or selected main circuit."""

    op: Literal["remove_circuit", "set_main_circuit"]
    id: int


class RomChange(_OwnedChange):
    """Target and explicit extent programmed in document ROM."""

    op: Literal["write_rom"]
    id: int
    address: int
    mode: Literal["overlay", "replace"]
    count: int


class PlaChange(_OwnedChange):
    """Target and updated PLA cells."""

    op: Literal["edit_pla"]
    id: int
    cells: list[Data]


class LabelChange(_OwnedChange):
    """Circuit whose interface label was edited."""

    op: Literal["set_circuit_label"]


PatchChange: TypeAlias = (
    RomChange
    | PlaChange
    | LabelChange
    | AddComponentChange
    | AddPluginChange
    | UpdatePluginChange
    | UpdateComponentChange
    | MoveChange
    | RemoveChange
    | AddWireChange
    | AppearanceChange
    | LayoutChange
    | ConnectPortsChange
    | ConnectNetChange
    | RouteNetsChange
    | ExtractChange
    | PartitionChange
    | AddCircuitChange
    | RenameCircuitChange
    | DefinitionChange
)


class _FinalStatus(TypedDict):
    """Resolution of a reference at the end of a successful batch."""

    status: Literal["present", "moved", "removed"]


class FinalComponent(_FinalStatus, total=False):
    """Final world geometry for present parts, or the new identity of a moved part."""

    kind: str
    id: int
    circuit: int
    agent_id: str
    position: list[int]
    facing: Facing
    bounds: list[list[int]]
    label_bounds: list[list[int]] | None
    visual_bounds: list[list[int]]
    ports: list[PortSnapshot]


class _Inspections(TypedDict, total=False):
    """Optional projections from the same normalized candidate."""

    diff: Data
    check: CheckResult
    metrics: MetricsResult
    netlist: NetlistResult
    final: list[Data]
    moved: list[Data]
    aliases: dict[str, list[int]]


class PlannedPlacement(TypedDict):
    """Selected anchor and facing, with the placement decision."""

    id: int
    position: list[int]
    facing: Facing
    previous_position: list[int]
    previous_facing: Facing
    rotated: bool
    column: int | None
    row: int | None
    reason: str
    pinned: bool
    keep_facing: bool


class PlannedBoundary(TypedDict):
    """Directional cut and original endpoint witnesses."""

    net: int
    pin: int
    inside_guide: Data | None
    outside_guide: Data | None
    endpoint: Endpoint
    inside: list[Endpoint]
    outside: list[Endpoint]
    drivers: list[Data]
    bits: int
    output: bool
    label: str
    pin_at: list[int]
    symbol_at: list[int]


class Proposal(TypedDict, total=False):
    """Operation-specific decisions on a disposable candidate."""

    circuit: int
    op: str
    name: str
    new_circuit_id: int
    new_circuit_agent_id: str
    instance_id: int
    instance_agent_id: str
    boundary_pins: list[BoundaryPin]
    ordered_columns: list[list[int]]
    placements: list[PlannedPlacement]
    candidate_ids: list[int]
    exclusions: list[Data]
    boundaries: list[PlannedBoundary]
    position: list[int]
    slots: list[AppearancePortSnapshot]
    parent_contacts: list[Data]
    budget: Data
    extracted: list[Proposal]
    moved_components: int | list[MovedComponent]


class PlanResult(_Baseline):
    """Read-only proposal with a revision for explicit replay."""

    base_revision: int
    proposal: Proposal


class _PreviewState(TypedDict, total=False):
    """Candidate state reported by a dry run."""

    projected_revision: int
    projected_dirty: bool


class PatchResult(_Baseline, _Inspections, _PreviewState):
    """One change per operation. A dry run reports the same plan without applying it."""

    dry_run: bool
    changed: bool
    changes: list[PatchChange]
    base_revision: int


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


class SaveResult(_Live):
    """New disk baseline and optional backup of the replaced revision."""

    path: str
    saved: bool
    source_sha256: str
    backup_path: str | None


class ConvertResult(_Baseline):
    """Independent destination and digest. The original session keeps its binding."""

    path: str
    format: Literal["lrs", "circ"]
    sha256: str


class SignalTarget(TypedDict, total=False):
    """Choose one of id, agent_id or label plus an optional instance path and port index or routing name."""

    id: int
    agent_id: str
    label: str
    port: int | str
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


class SignalIssue(TypedDict):
    """One resolved port issue at the observed Stable boundary."""

    issue: Literal["x", "e", "width_mismatch"]
    path: list[int]
    circuit: int
    net: int
    component: int
    port: int
    driver: SignalValue | None
    resolved: SignalValue
    bit_indices: list[int]
    tick: int
    step: int
    pending: bool


class _Observation(TypedDict, total=False):
    """Optional scoped issues and Stable progress."""

    report: Data
    fault: Data | None
    issues: list[SignalIssue]
    observation: Data


class _Projection(_Runtime, _Observation):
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


class ControlResult(_Reason, _Observation):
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
    """One observation in watch order. Inputs and manual batches can be unsettled."""

    step_index: int | None
    tick: int
    relative_tick: int
    batch: int
    settled: bool
    values: list[str]


class ResolvedSignal(TypedDict):
    """Concrete component and routing port for a resolved target."""

    component: _ScopedComponent
    port: int
    port_name: str


class PredicateLeaf(ResolvedSignal):
    """Last sampled operands and result of one predicate leaf."""

    predicate: Condition
    matched: bool
    observed: SignalValue
    previous: SignalValue | None


class _DeadlinePosition(TypedDict, total=False):
    """Position in a test when applicable."""

    step_index: int
    tick: int
    relative_tick: int


class Deadline(_DeadlinePosition):
    """Predicate outcome and zero-based matching leaf indices in traversal order."""

    ticks: int
    ticks_advanced: int
    matched: bool
    expired: bool
    require_match: bool
    matched_leaves: list[int]
    leaves: list[PredicateLeaf]


class _RunExtras(TypedDict, total=False):
    """Run options can add sampled values, a full state and waveform metadata."""

    trace: list[TraceSample]
    recent_trace: list[TraceSample]
    deadline: Deadline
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


class ExplanationOptions(TypedDict, total=False):
    """Optional signal and traversal budgets to use before disposing of a failed case."""

    target: Watch
    path: Sequence[Selector]
    bits: Sequence[int]
    max_depth: int
    max_nodes: int


class ExplanationNode(TypedDict):
    """One scoped terminal bit. The local net and bit IDs apply to this revision."""

    id: int
    path: list[int]
    circuit: int
    component: int
    kind: str
    port: int
    bit: int
    net_id: int
    bit_id: int | None
    role: Literal["resolved", "drive", "pull", "alias"]
    inlined: bool
    resolved: str
    drive: str | None
    pull: str | None
    finding: str | None
    stop: str | None
    fault: str | None


ExplanationEdge = TypedDict(
    "ExplanationEdge",
    {
        "from": int,
        "to": int,
        "relation": str,
        "cycle": bool,
        "shared": bool,
        "possible": bool,
    },
)


class SignalExplanation(TypedDict):
    """Bounded upstream graph of an already committed signal."""

    resolved_target: ResolvedSignal
    bits: list[int]
    tick: int
    step: int
    pending_count: int
    pending: bool
    settled: bool
    max_depth: int
    max_nodes: int
    roots: list[int]
    nodes: list[ExplanationNode]
    edges: list[ExplanationEdge]
    truncated: bool
    truncation: list[str]


class _FailureFields(TypedDict, total=False):
    """Evidence depends on the failed operation."""

    explanation: SignalExplanation
    explanation_stop: str
    explanation_error: Data
    target: Watch
    resolved_target: ResolvedSignal | ResolvedMemory
    address: int
    start_address: int
    differing_bits: list[int]
    differing_mask: int
    deadline: Deadline


class ResolvedMemory(TypedDict):
    """Resolved RAM or ROM instance."""

    component: _ScopedComponent


class TestFailure(_FailureFields):
    """First mismatching assertion, zero-based step, observed value and recent samples."""

    step_index: int
    tick: int
    assertion: Data
    message: str
    expected: int | str | list[int] | Condition
    actual: SignalValue | list[int] | bool
    recent_trace: list[TraceSample]


class _TestEvidence(TypedDict, total=False):
    """Recent watched samples and outcomes for executed run predicates."""

    trace: list[TraceSample]
    deadlines: list[Deadline]


class SimTestResult(_TestEvidence):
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


class CaseResult(_Case, _TestEvidence, total=False):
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


class Replay(Counterexample):
    """Indexed differing vector with output pair and bit details."""

    vector_index: int
    differences: list[Data]


class _Difference(TypedDict, total=False):
    """A failed equivalence check provides a replayable counterexample."""

    counterexample: Counterexample


class ComparedCircuit(CircuitInfo, _Probes, total=False):
    """Comparison target with path when another project supplied the definition."""

    path: str


class EquivalenceResult(_Verification, _Difference):
    """Check proof to distinguish exhaustive binary coverage from deterministic sampling."""

    counterexamples: list[Replay]
    seed: int
    vector_counts: dict[str, int]
    planned_vectors: dict[str, int]
    pairings: dict[str, list[Data]]
    circuit_a: ComparedCircuit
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


class RouteBlocker(TypedDict, total=False):
    """Observed contact or occupied body, scoped to one routing trial."""

    reason: str
    component_id: int | None
    wire_id: int | None
    foreign_net: int | None
    bounds: list[list[int]] | None
    segment: list[list[int]]
    point: list[int]


class RouteSearch(TypedDict):
    """Final search window and cumulative work on the failed leg."""

    window: list[list[int]]
    pops_used: int
    pop_limit: int


class RouteFailure(TypedDict, total=False):
    """Available evidence depends on the routing phase and failure kind."""

    phase: str
    op_index: int
    attribution: Literal["exact", "prefix_candidate"]
    field_path: str
    circuit: int
    ports: list[list[int]]
    net_index: int
    request_index: int
    trial_index: int
    tap_index: int
    tap_at: list[int]
    endpoint: Endpoint
    selector: Endpoint
    endpoint_index: int
    waypoint_index: int
    conflict_point: list[int]
    leg: dict[str, list[int] | None]
    blocked_nets: list[int]
    reason: str
    blockers: list[RouteBlocker]
    search: RouteSearch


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

    def route_details(self) -> RouteFailure | None:
        """Return available routing evidence without interpreting message text."""
        if (
            self.code in ("route_blocked", "invalid_route")
            or self.details.get("phase") == "route"
            or "net_index" in self.details
            or "ports" in self.details
        ):
            return cast(RouteFailure, self.details)
        return None


class _RoutingLimits(TypedDict, total=False):
    """Only supplied thresholds and non-default intent travel on the wire."""

    intent: Intent
    max_wire_span: int
    max_crossings: int
    max_fanout_direct: int


class RoutingOptions(_RoutingLimits):
    """Serialized routing options."""

    tunnel_policy: TunnelPolicy
    preset: RoutingPreset
    congestion_passes: int


class _SheetLimits(TypedDict, total=False):
    """Optional partition budgets."""

    max_components_per_sheet: int
    max_external_ports: int


class SubcircuitOptions(_SheetLimits):
    """Serialized partitioning switch and size limits."""

    auto_subcircuits: bool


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
    intent: Intent = "legacy"

    def to_dict(self) -> RoutingOptions:
        """Serialize policy fields and omit unset thresholds."""
        result: RoutingOptions = {
            "tunnel_policy": self.tunnel_policy,
            "preset": self.preset,
            "congestion_passes": self.congestion_passes,
        }
        if self.max_wire_span is not None:
            result["max_wire_span"] = self.max_wire_span
        if self.max_crossings is not None:
            result["max_crossings"] = self.max_crossings
        if self.max_fanout_direct is not None:
            result["max_fanout_direct"] = self.max_fanout_direct
        if self.intent != "legacy":
            result["intent"] = self.intent
        return result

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
        """Serialize policy fields and omit unset thresholds."""
        result: SubcircuitOptions = {"auto_subcircuits": self.auto_subcircuits}
        if self.max_components_per_sheet is not None:
            result["max_components_per_sheet"] = self.max_components_per_sheet
        if self.max_external_ports is not None:
            result["max_external_ports"] = self.max_external_ports
        return result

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
        """Serialize policy fields and omit unset thresholds."""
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
    # Protocol 2 distinguishes an omitted argument from explicit JSON null.
    return {key: value for key, value in fields.items() if value is not None}


def _unique_object(pairs: list[tuple[str, Any]]) -> Data:
    value = dict(pairs)
    if len(value) != len(pairs):
        raise ValueError("Duplicate field in CLI reply.")
    return value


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
            [*command, "serve", "--protocol", "2"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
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
            if client._exchange({"auth": token}) != {}:
                raise CliError("invalid_json", "Malformed CLI authentication reply.")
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
        try:
            reply = json.loads(line, object_pairs_hook=_unique_object)
        except ValueError as exc:
            raise CliError("invalid_json", "Malformed CLI reply.") from exc
        if not isinstance(reply, dict):
            raise CliError("invalid_json", "Expected a CLI reply object.")
        version = reply.get("protocol")
        if type(version) is not int or version != 2:
            raise CliError(
                "unsupported_protocol",
                "Expected CLI protocol 2.",
                {"expected": 2, "received": version},
            )
        if (
            reply.get("ok") is True
            and set(reply) == {"protocol", "ok", "data"}
            and isinstance(reply["data"], dict)
        ):
            return cast(Data, reply["data"])
        if reply.get("ok") is False and set(reply) == {"protocol", "ok", "error"}:
            error = reply["error"]
            if (
                isinstance(error, dict)
                and set(error) == {"code", "message", "details"}
                and isinstance(error["code"], str)
                and isinstance(error["message"], str)
                and isinstance(error["details"], dict)
            ):
                raise CliError(error["code"], error["message"], error["details"])
        raise CliError("invalid_json", "Malformed CLI reply envelope.")

    def call(self, tool: str, /, **arguments: Any) -> Mapping[str, Any]:
        """Pass the tool name positionally and supply named protocol arguments."""
        return self._exchange({"protocol": 2, "tool": tool, "arguments": arguments})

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
        return cast(ComponentGeometry, self.call("component_geometry", **arguments))

    def create(
        self,
        path: File,
        main: str | None = None,
        id_seed: str | None = None,
        *,
        seed_direction_case: SeedDirectionCase | None = None,
    ) -> Project:
        """Start an unsaved .lrs project in an existing directory with main circuit ID 1.

        Supply id_seed (1–128 characters) for repeatable IDs and save explicitly.
        Use seed_direction_case="display" only for seeds derived from display-cased snapshots.
        """
        return Project(
            self,
            cast(
                ProjectInfo,
                self.call(
                    "project_create",
                    path=path,
                    **_supplied(
                        main=main,
                        id_seed=id_seed,
                        seed_direction_case=seed_direction_case,
                    ),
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

    def call(self, tool: str, /, **arguments: Any) -> Mapping[str, Any]:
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

    def snapshot(
        self, circuit: Selector | None = None, *, fields: Sequence[str] | None = None
    ) -> ProjectSnapshot:
        """Read definitions, port names, bounds and source metadata for the current in-memory document."""
        return cast(
            ProjectSnapshot,
            self.call("project_snapshot", **_supplied(circuit=circuit, fields=fields)),
        )

    def netlist(
        self,
        circuit: Selector | None = None,
        *,
        include_wires: bool = False,
        include_bits: bool = False,
    ) -> NetlistResult:
        """Read logical nets for all definitions or one selected by ID or name."""
        return cast(
            NetlistResult,
            self.call(
                "project_netlist",
                **_supplied(
                    circuit=circuit,
                    include_wires=include_wires or None,
                    include_bits=include_bits or None,
                ),
            ),
        )

    def metrics(
        self,
        circuit: Selector | None = None,
        *,
        labels: Literal["estimated"] | None = None,
        nets: Literal["top10", "all"] | None = None,
        sort: Literal["span", "wire_length"] | None = None,
    ) -> MetricsResult:
        """Measure wiring and inspect layout for one circuit or all definitions."""
        return cast(
            MetricsResult,
            self.call(
                "project_metrics",
                **_supplied(circuit=circuit, labels=labels, nets=nets, sort=sort),
            ),
        )

    def check(
        self,
        circuit: Selector | None = None,
        *,
        detail: Literal["ports", "cycles", "all"] | None = None,
    ) -> CheckResult:
        """Read electrical diagnostics. Check result["ok"] for circuit errors."""
        return cast(
            CheckResult,
            self.call("project_check", **_supplied(circuit=circuit, detail=detail)),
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
        *,
        guard: Guard | None = None,
        inspect: Sequence[Inspection] | None = None,
        policy: AuthoringPolicy | RoutingPolicy | None = None,
    ) -> EditBatch:
        """Collect one atomic patch. Use 'with project.edit() as batch' and inspect batch.result afterward.

        Exceptions discard pending operations. dry_run previews without changing the session.
        """
        return EditBatch(
            self,
            dry_run,
            policy=policy,
            guard=guard,
            inspect=inspect,
        )

    def plan(
        self,
        op: Data,
        *,
        after: PatchBuilder | Sequence[Data] = (),
        guard: Guard | None = None,
    ) -> PlanResult:
        """Review an operation after a disposable prefix. Check session_id and replay with guard.revision set to base_revision."""
        return cast(
            PlanResult,
            self.call(
                "project_plan",
                prefix_ops=after.ops if isinstance(after, PatchBuilder) else after,
                op=op,
                **_supplied(guard=guard),
            ),
        )

    def patch(
        self,
        ops: PatchBuilder | Sequence[Data],
        dry_run: bool = False,
        *,
        guard: Guard | None = None,
        inspect: Sequence[Inspection] | None = None,
    ) -> PatchResult:
        """Preview or commit an atomic batch. Applied edits invalidate simulation."""
        return cast(
            PatchResult,
            self.call(
                "project_patch",
                ops=ops.ops if isinstance(ops, PatchBuilder) else ops,
                dry_run=dry_run,
                **_supplied(
                    guard=guard,
                    inspect=inspect,
                ),
            ),
        )

    def save(self, *, guard: Guard | None = None, backup: bool = True) -> SaveResult:
        """Publish to the bound path with a revision check and optional one-generation backup. Returns source_sha256."""
        return cast(
            SaveResult,
            self.call(
                "project_save",
                backup=backup,
                **_supplied(guard=guard),
            ),
        )

    def convert(
        self,
        output: File,
        *,
        guard: Guard | None = None,
        backup: bool = True,
    ) -> ConvertResult:
        """Write a separate copy while keeping the current session binding."""
        return cast(
            ConvertResult,
            self.call(
                "project_convert",
                output=output,
                backup=backup,
                **_supplied(guard=guard),
            ),
        )


Snap: TypeAlias = Literal["ceil", "floor", "nearest", "none"]


@dataclass(frozen=True)
class Axis:
    """One component coordinate, resolved by the host at operation time."""

    ref: ComponentRef
    axis: Literal["x", "y"]
    feature: str | None = None
    port: Selector | None = None
    delta: int = 0
    attachment: str | None = None
    self_port: Selector | None = None
    snap: Snap | None = None

    def __add__(self, delta: int) -> Axis:
        """Offset this target without changing its source."""
        return replace(self, delta=self.delta + delta)

    def __sub__(self, delta: int) -> Axis:
        """Subtract a world-space offset from this target."""
        return self + (-delta)


@dataclass(frozen=True)
class Bounds:
    """World-space feature expressions for the body or visual rectangle."""

    ref: ComponentRef
    feature: Literal["bounds", "visual"]

    @property
    def left(self) -> Axis:
        """Read the left coordinate after preceding operations."""
        return Axis(self.ref, "x", feature=self.feature + ".left")

    @property
    def right(self) -> Axis:
        """Read the right coordinate after preceding operations."""
        return Axis(self.ref, "x", feature=self.feature + ".right")

    @property
    def center_x(self) -> Axis:
        """Read the center_x coordinate after preceding operations."""
        return Axis(self.ref, "x", feature=self.feature + ".center_x")

    @property
    def top(self) -> Axis:
        """Read the top coordinate after preceding operations."""
        return Axis(self.ref, "y", feature=self.feature + ".top")

    @property
    def bottom(self) -> Axis:
        """Read the bottom coordinate after preceding operations."""
        return Axis(self.ref, "y", feature=self.feature + ".bottom")

    @property
    def center_y(self) -> Axis:
        """Read the center_y coordinate after preceding operations."""
        return Axis(self.ref, "y", feature=self.feature + ".center_y")


@dataclass(frozen=True)
class Placement:
    """A point with two independently resolved axes."""

    x: int | Axis
    y: int | Axis


Position: TypeAlias = Point | Placement


def place(*, x: int | Axis, y: int | Axis) -> Placement:
    """Combine literal coordinates or scoped axis expressions without rounding."""
    return Placement(x, y)


def align(self_feature: str, target_expr: Axis, *, snap: Snap | None = None) -> Axis:
    """Attach a rotated local anchor or edge to a target coordinate."""
    return replace(target_expr, attachment=self_feature, self_port=None, snap=snap)


def align_port(
    self_port: Selector, target_expr: Axis, *, snap: Snap | None = None
) -> Axis:
    """Attach a named or numbered local port along this axis."""
    return replace(target_expr, self_port=self_port, attachment=None, snap=snap)


@dataclass(frozen=True)
class ViaX:
    """Vertical routing corridor at world coordinate x."""

    x: int | Axis


@dataclass(frozen=True)
class ViaY:
    """Horizontal routing corridor at world coordinate y."""

    y: int | Axis


Waypoint: TypeAlias = Position | ViaX | ViaY
Trunk: TypeAlias = ViaX | ViaY | Sequence[Position]


def _rounded(expr: int | Axis, snap: Snap | None) -> int | Axis:
    if snap is None:
        return expr
    if isinstance(expr, int):
        raise TypeError("Use snap with a relative coordinate.")
    return replace(expr, snap=snap)


def via_x(x: int | Axis, *, snap: Snap | None = None) -> ViaX:
    """Select a vertical corridor at x for a waypoint or shared trunk."""
    return ViaX(_rounded(x, snap))


def via_y(y: int | Axis, *, snap: Snap | None = None) -> ViaY:
    """Select a horizontal corridor at y for a waypoint or shared trunk."""
    return ViaY(_rounded(y, snap))


def _guide_fields(
    waypoints: Sequence[Waypoint] | None,
    trunk: Trunk | None,
    route_mode: RouteMode | None,
    corner: RouteCorner | None,
) -> Data:
    def guide(item: Waypoint) -> object:
        return item if isinstance(item, (ViaX, ViaY, Placement)) else list(item)

    return _supplied(
        trunk=trunk
        if trunk is None or isinstance(trunk, (ViaX, ViaY))
        else [guide(p) for p in trunk],
        waypoints=None if waypoints is None else [guide(item) for item in waypoints],
        route_mode=route_mode,
        corner=corner,
    )


@dataclass(frozen=True)
class AgentId:
    """Persistent ID distinguished from a patch-local alias."""

    value: str


Owner: TypeAlias = Selector | AgentId


def _selector(selector: Owner) -> Data:
    if isinstance(selector, AgentId):
        return {"agent_id": selector.value}
    return {"id" if isinstance(selector, int) else "alias": selector}


def _tunnel_name(name: str | None, tunnel_name: str | None) -> str | None:
    if name is not None and tunnel_name is not None:
        raise ValueError("Supply name or tunnel_name, not both.")
    return name if name is not None else tunnel_name


class PatchBuilder:
    """Build a single atomic batch. A string circuit is a batch-local alias.

    Use endpoint dictionaries such as {"alias": "a", "port": "io"}.
    Pass an AuthoringPolicy with congested or auto routing to allow
    tunnel fallback on automatic routes. Guided paths always require wires.
    """

    ops: list[Data]
    fallback: RouteFallback

    def __init__(
        self,
        circuit: Owner = 1,
        *,
        policy: AuthoringPolicy | RoutingPolicy | None = None,
    ) -> None:
        """Choose the default owner (ID 1 or an alias) and optional policy for subsequent edits."""
        self.ops = []
        self._circuit = circuit
        self._aliases: set[str] = set()
        if isinstance(policy, RoutingPolicy):
            policy = AuthoringPolicy(policy)
        self._policy = (
            deepcopy(policy) if policy and policy.routing.intent == "strict" else policy
        )
        self._related: dict[tuple[Owner, str, Owner], list[int]] = {}
        self._created: dict[tuple[Owner, str, Owner], int] = {}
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

    def _encode(self, owner: Owner, item: Any) -> Any:
        def axis(expr: int | Axis, name: str) -> int | Data:
            if isinstance(expr, int):
                return expr
            if expr.axis != name:
                raise ValueError(f"Expected a {name} coordinate.")
            selector = CircuitBuilder(self, owner)._target(expr.ref)
            return _supplied(
                of=selector,
                feature=expr.feature,
                port=expr.port,
                delta=expr.delta or None,
                self=expr.attachment,
                self_port=expr.self_port,
                snap=expr.snap,
            )

        if isinstance(item, Placement):
            return {"x": axis(item.x, "x"), "y": axis(item.y, "y")}
        if isinstance(item, ViaX):
            return {"x": axis(item.x, "x")}
        if isinstance(item, ViaY):
            return {"y": axis(item.y, "y")}
        if isinstance(item, dict):
            return {k: self._encode(owner, v) for k, v in item.items()}
        if isinstance(item, list):
            return [self._encode(owner, v) for v in item]
        return item

    def _routing(self, op: str, fields: Data) -> None:
        bound = self._policy or AuthoringPolicy()
        provided = fields.get("policy")
        auto = op == "auto_partition"
        routing = (
            (provided.get("routing", {}) if auto else provided)
            if provided is not None
            else bound.routing.to_dict()
        )
        intent = fields.get("intent") or routing.get("intent", "legacy")
        if intent == "strict" or (
            fields.get("intent") == "legacy" and routing.get("intent") == "strict"
        ):
            effective = {**routing, "intent": intent}
            fields["intent"] = intent
            fields["policy"] = (
                {**(provided or bound.to_dict()), "routing": effective}
                if auto
                else effective
            )
        if (
            intent == "legacy"
            and op in ("connect_ports", "connect_net", "extract_subcircuit")
            and fields.get("fallback") is None
        ):
            fixed = op == "connect_net" and (
                fields.get("root") is not None or fields.get("taps")
            )
            fields["fallback"] = "error" if fixed else self.fallback

    def _index(self, owner: Owner, op: str, fields: Data) -> None:
        index = len(self.ops)

        def link(key: tuple[Owner, str, Owner], created: bool = False) -> None:
            entries = self._related.setdefault(key, [])
            if not entries or entries[-1] != index:
                entries.append(index)
            if created:
                self._created[key] = index

        def component(
            target: Data, kind: str = "component", created: bool = False
        ) -> None:
            if "id" in target:
                link((owner, kind, target["id"]), created)
            elif "agent_id" in target:
                link((owner, kind, AgentId(target["agent_id"])), created)
            elif isinstance(target.get("alias"), str):
                link((owner, kind, target["alias"]), created)

        if op != "add_circuit":
            link((owner, "circuit", owner))
        if op in (
            "add_component",
            "add_plugin",
            "update_component",
            "move_component",
            "remove_component",
            "update_plugin",
        ):
            component(fields, created=op.startswith("add_"))
        if op == "add_component" and fields.get("kind") == "Subcircuit":
            child = fields.get("circuit_id", fields.get("circuit_target_alias"))
            if "circuit_agent_id" in fields:
                child = AgentId(fields["circuit_agent_id"])
            if child is not None:
                link((child, "circuit", child))
        if op in ("write_rom", "edit_pla"):
            component(fields["target"])
        if op == "remove_wire":
            component(fields, "wire")
        if op == "connect_ports":
            component(fields["from"])
            component(fields["to"])
        for key in ("pinned", "keep_facing"):
            for target in fields.get(key) or ():
                component(target)
        for column in fields.get("columns") or ():
            for target in column:
                component(target)

        def net_selectors(net: Data) -> None:
            for target in net.get("endpoints") or ():
                component(target)
            if net.get("root") is not None:
                component(net["root"])
            for tap in net.get("taps") or ():
                component(tap.get("endpoint", {}))

        if op == "connect_net":
            net_selectors(fields)
        for net in fields.get("nets") or ():
            if isinstance(net, dict):
                net_selectors(net)
            else:
                for target in net:
                    component(target)
        if op in ("set_appearance", "update_appearance"):
            for placement in fields.get("ports") or fields.get("bindings") or ():
                component(placement.get("pin", {}))
        if op in ("add_circuit", "extract_subcircuit", "auto_partition"):
            for group in fields.get("groups") or [fields]:
                for target in group.get("components", ()):
                    component(target)
                for boundary in group.get("boundaries") or ():
                    component(boundary.get("endpoint", {}))
                if isinstance(alias := group.get("alias"), str):
                    link((alias, "circuit", alias), True)
                if isinstance(instance := group.get("instance_alias"), str):
                    component({"alias": instance}, created=True)

    def _add(
        self, op: str, circuit: Owner | None = None, **fields: Any
    ) -> PatchBuilder:
        owner = self._circuit if circuit is None else circuit
        if op in ("rename_circuit", "remove_circuit", "set_main_circuit"):
            fields.update(_selector(owner))
        elif op != "add_circuit":
            if isinstance(owner, AgentId):
                fields["owner_agent_id"] = owner.value
            else:
                fields["circuit_alias" if isinstance(owner, str) else "circuit"] = owner
        if op in (
            "connect_ports",
            "connect_net",
            "extract_subcircuit",
            "route_nets",
            "auto_partition",
        ):
            self._routing(op, fields)
        for key in (
            "position",
            "from",
            "to",
            "trunk",
            "waypoints",
            "nets",
            "taps",
            "boundaries",
            "groups",
        ):
            if key in fields:
                fields[key] = self._encode(owner, fields[key])
        self._index(owner, op, fields)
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
        position: Position,
        *,
        alias: str | None = None,
        properties: Data | None = None,
        circuit: Owner | None = None,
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
        position: Position,
        *,
        source: Data | None = None,
        facing: Facing | None = None,
        font: Mapping[str, object] | None = None,
        color: Sequence[int] | None = None,
        properties: Mapping[str, str] | None = None,
        alias: str | None = None,
        circuit: Owner | None = None,
        **fields: Any,
    ) -> PatchBuilder:
        """Place a Wasm tool by source or recorded plugin and version with string properties."""
        return self._add(
            "add_plugin",
            circuit,
            tool=tool,
            position=position,
            source=source,
            facing=facing,
            font=font,
            color=color,
            properties=properties,
            alias=alias,
            **fields,
        )

    def set_appearance(
        self,
        circuit: Owner | None = None,
        *,
        require_all_pins: bool | None = None,
        **layout: Any,
    ) -> PatchBuilder:
        """Set a grid-aligned symbol using width, height, title, colors and Pin placements."""
        return self._add(
            "set_appearance", circuit, require_all_pins=require_all_pins, **layout
        )

    def update_appearance(
        self,
        circuit: Owner | None = None,
        *,
        bindings: Sequence[Data],
        preserve_artwork: bool = True,
    ) -> PatchBuilder:
        """Move exact drawing bindings on an existing custom symbol."""
        return self._add(
            "update_appearance",
            circuit,
            bindings=bindings,
            preserve_artwork=preserve_artwork,
        )

    def reset_appearance(self, circuit: Owner | None = None) -> PatchBuilder:
        """Restore the default symbol while preserving parent wire coordinates."""
        return self._add("reset_appearance", circuit)

    def connect_ports(
        self,
        source: Data,
        target: Data,
        *,
        circuit: Owner | None = None,
        fallback: RouteFallback | None = None,
        intent: Intent | None = None,
        style: RouteStyle | None = None,
        name: str | None = None,
        tunnel_name: str | None = None,
        policy: RoutingPolicy | None = None,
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
            intent=intent,
            style=style,
            policy=policy.to_dict() if policy else None,
            tunnel_name=_tunnel_name(name, tunnel_name),
            **_guide_fields(waypoints, trunk, route_mode, corner),
            **options,
        )

    def connect_net(
        self,
        endpoints: Sequence[Data],
        *,
        circuit: Owner | None = None,
        fallback: RouteFallback | None = None,
        intent: Intent | None = None,
        style: RouteStyle | None = None,
        name: str | None = None,
        tunnel_name: str | None = None,
        policy: RoutingPolicy | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        route_mode: RouteMode | None = None,
        root: Data | None = None,
        taps: Sequence[Data] | None = None,
        allow_reverse: bool | None = None,
        name_mode: Literal["automatic", "exact"] | None = None,
        hard_limits: HardLimits | None = None,
        explain: bool | None = None,
        corner: RouteCorner | None = None,
        **options: Any,
    ) -> PatchBuilder:
        """Route 2–64 endpoints along an optional trunk. Waypoints require two endpoints."""
        return self._add(
            "connect_net",
            circuit,
            root=root,
            taps=taps,
            allow_reverse=allow_reverse,
            name_mode=name_mode,
            hard_limits=hard_limits,
            explain=explain,
            endpoints=endpoints,
            fallback=fallback,
            intent=intent,
            style=style,
            policy=policy.to_dict() if policy else None,
            tunnel_name=_tunnel_name(name, tunnel_name),
            **_guide_fields(waypoints, trunk, route_mode, corner),
            **options,
        )

    def layout_circuit(
        self,
        circuit: Owner,
        nets: Sequence[Sequence[Data]] | None = None,
        *,
        columns: Sequence[Sequence[Data]] | None = None,
        keep_facing: Sequence[Data] | None = None,
        pinned: Sequence[Data] | None = None,
        origin: Point | None = None,
        column_gap: int | None = None,
        row_gap: int | None = None,
        place_single_fanout_constants: bool | None = None,
        clear_wires: bool | None = None,
        wire_action: WireAction | None = None,
    ) -> PatchBuilder:
        """Place components using explicit endpoint lists or current connectivity."""
        return self._add(
            "layout_circuit",
            circuit,
            nets=nets,
            columns=columns,
            keep_facing=keep_facing,
            pinned=pinned,
            origin=origin,
            column_gap=column_gap,
            row_gap=row_gap,
            place_single_fanout_constants=place_single_fanout_constants,
            clear_wires=clear_wires,
            wire_action=wire_action,
        )

    def route_nets(
        self,
        circuit: Owner,
        nets: Sequence[Data],
        policy: RoutingPolicy | RoutingOptions | Data | None = None,
        *,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        intent: Intent | None = None,
    ) -> PatchBuilder:
        """Route a batch using the bound routing policy unless overridden."""
        if policy is None and self._policy is not None:
            policy = self._policy.routing
        return self._add(
            "route_nets",
            circuit,
            order=order,
            explain=explain,
            nets=nets,
            intent=intent,
            policy=policy.to_dict() if isinstance(policy, RoutingPolicy) else policy,
        )

    def auto_partition(
        self,
        circuit: Owner,
        groups: Sequence[Data] | None = None,
        policy: AuthoringPolicy | AuthoringOptions | Data | None = None,
        name_prefix: str | None = None,
        *,
        intent: Intent | None = None,
    ) -> PatchBuilder:
        """Extract explicit groups or infer connected groups under the policy."""
        if policy is None:
            policy = self._policy
        return self._add(
            "auto_partition",
            circuit,
            groups=groups,
            intent=intent,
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
        circuit: Owner | None = None,
        fallback: RouteFallback | None = None,
        intent: Intent | None = None,
        policy: RoutingPolicy | None = None,
        boundaries: Sequence[Data] | None = None,
        appearance: Data | None = None,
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
            boundaries=boundaries,
            appearance=appearance,
            position=position,
            fallback=fallback,
            intent=intent,
            policy=policy.to_dict() if policy else None,
        )

    def _part(
        self, ref: ComponentRef | Owner | Mapping[str, object], circuit: Owner | None
    ) -> Data:
        if isinstance(ref, ComponentRef):
            return CircuitBuilder(
                self, self._circuit if circuit is None else circuit
            )._target(ref)
        return dict(ref) if isinstance(ref, Mapping) else _selector(ref)

    def write_rom(
        self,
        ref: ComponentRef | Owner | Mapping[str, object],
        *,
        address: int,
        mode: Literal["overlay", "replace"],
        words: Sequence[int | str] | None = None,
        hex_path: File | None = None,
        circuit: Owner | None = None,
    ) -> PatchBuilder:
        """Write explicit words or a v2.0 raw file into document ROM."""
        return self._add(
            "write_rom",
            circuit,
            target=self._part(ref, circuit),
            address=address,
            mode=mode,
            words=words,
            hex_path=hex_path,
        )

    def edit_pla(
        self,
        ref: ComponentRef | Owner | Mapping[str, object],
        *,
        cells: Sequence[Mapping[str, object]],
        circuit: Owner | None = None,
    ) -> PatchBuilder:
        """Change selected zero-based term and plane cells."""
        return self._add(
            "edit_pla", circuit, target=self._part(ref, circuit), cells=cells
        )

    def program_pla(
        self,
        ref: ComponentRef | Owner | Mapping[str, object],
        *,
        inputs: int,
        terms: int,
        outputs: int,
        input_plane: Sequence[Sequence[str]],
        output_plane: Sequence[Sequence[bool]],
        circuit: Owner | None = None,
    ) -> PatchBuilder:
        """Resize and replace both complete planes in one update."""
        return self.update_component(
            {
                "inputs": inputs,
                "terms": terms,
                "outputs": outputs,
                "input_plane": input_plane,
                "output_plane": output_plane,
            },
            circuit=circuit,
            **self._part(ref, circuit),
        )

    def set_label(
        self,
        text: str | None = None,
        *,
        up: Facing | None = None,
        font: Mapping[str, object] | None = None,
        color: RGB | None = None,
        circuit: Owner | None = None,
    ) -> PatchBuilder:
        """Edit the definition label shown inside its instances."""
        return self._add(
            "set_circuit_label", circuit, text=text, up=up, font=font, color=color
        )

    def move_component(
        self, position: Position, *, circuit: Owner | None = None, **target: Any
    ) -> PatchBuilder:
        """Move one selected component using host rerouting."""
        return self._add("move_component", circuit, position=position, **target)

    def update_component(
        self,
        properties: Mapping[str, object],
        *,
        circuit: Owner | None = None,
        **target: Any,
    ) -> PatchBuilder:
        """Apply related properties in one operation."""
        return self._add(
            "update_component", circuit, properties=dict(properties), **target
        )

    def update_plugin(
        self,
        properties: Mapping[str, str] | None = None,
        *,
        circuit: Owner | None = None,
        label: str | None = None,
        facing: Facing | None = None,
        font: Mapping[str, object] | None = None,
        color: Sequence[int] | None = None,
        **target: Any,
    ) -> PatchBuilder:
        """Edit raw plugin values and separate document fields."""
        return self._add(
            "update_plugin",
            circuit,
            properties=properties,
            label=label,
            facing=facing,
            font=font,
            color=color,
            **target,
        )

    def rename_circuit(self, name: str, circuit: Owner | None = None) -> PatchBuilder:
        """Rename a definition selected by ID, alias or persistent ID."""
        return self._add("rename_circuit", circuit, name=name)

    def remove_circuit(self, circuit: Owner | None = None) -> PatchBuilder:
        """Remove an unused definition."""
        return self._add("remove_circuit", circuit)

    def set_main_circuit(self, circuit: Owner | None = None) -> PatchBuilder:
        """Choose the project main definition."""
        return self._add("set_main_circuit", circuit)

    def set_property(
        self,
        key: str,
        value: Any,
        *,
        circuit: Owner | None = None,
        **target: Any,
    ) -> PatchBuilder:
        """Target a component by id, agent_id or alias."""
        return self._add("update_component", circuit, properties={key: value}, **target)

    def remove_component(
        self, *, circuit: Owner | None = None, **target: Any
    ) -> PatchBuilder:
        """Remove the component identified by id, agent_id or batch alias."""
        return self._add("remove_component", circuit, **target)

    def add_wire(
        self, start: Position, end: Position, circuit: Owner | None = None
    ) -> PatchBuilder:
        """Add an orthogonal segment. The final patch normalizes touching segments."""
        return self._add("add_wire", circuit, **{"from": start, "to": end})

    def remove_wire(
        self, *, circuit: Owner | None = None, **target: Any
    ) -> PatchBuilder:
        """Remove a wire by id or agent_id in the chosen definition."""
        return self._add("remove_wire", circuit, **target)


@dataclass(frozen=True)
class LayoutConfig:
    """Place logic on a 10-unit grid. Both gaps accept multiples of 10 from 20 to 1000.

    Use wire_action="reject" to protect wired sheets. Omission keeps legacy wire coordinates.
    """

    origin: Point = (40, 40)
    column_gap: int = 100
    row_gap: int = 60
    place_single_fanout_constants: bool = True
    clear_wires: bool | None = None
    wire_action: WireAction | None = None


@dataclass(frozen=True)
class ComponentRef:
    """A batch-local component. Index by port name or number, e.g. adder["A"] or pin[0]."""

    circuit: CircuitBuilder
    selector: Owner

    @property
    def visual(self) -> Bounds:
        """Select estimated visual edges or centers."""
        return Bounds(self, "visual")

    @property
    def bounds(self) -> Bounds:
        """Select rotated body and terminal edges or centers."""
        return Bounds(self, "bounds")

    @property
    def x(self) -> Axis:
        """Select the world x coordinate of this anchor."""
        return Axis(self, "x", feature="anchor")

    @property
    def y(self) -> Axis:
        """Select the world y coordinate of this anchor."""
        return Axis(self, "y", feature="anchor")

    def __getitem__(self, port: Selector) -> PortRef:
        """Select a zero-based port or a snapshot name (exact match first) without an RPC."""
        return PortRef(self, port)


@dataclass(frozen=True)
class PortRef:
    """Logical endpoint, resolved by the host after earlier edits in this batch."""

    component: ComponentRef
    port: Selector

    @property
    def x(self) -> Axis:
        """Select the world x coordinate of this port."""
        return Axis(self.component, "x", port=self.port)

    @property
    def y(self) -> Axis:
        """Select the world y coordinate of this port."""
        return Axis(self.component, "y", port=self.port)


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
class Tap:
    """Attach the exact endpoint at a required junction."""

    endpoint: PortRef
    at: Position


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
    root: PortRef | None = None
    taps: Sequence[Tap] | None = None
    allow_reverse: bool | None = None
    name_mode: Literal["automatic", "exact"] | None = None
    hard_limits: HardLimits | None = None


Net: TypeAlias = NetSpec | Sequence[PortRef]


@dataclass(frozen=True)
class Boundary:
    """Select one cut net by endpoint and optionally constrain either side."""

    endpoint: PortRef
    label: str | None = None
    pin_at: Point | None = None
    symbol_at: Point | None = None
    inside_guide: Data | None = None
    outside_guide: Data | None = None
    bits: int | None = None
    output: bool | None = None


@dataclass(frozen=True)
class PartitionGroup:
    """Extract disjoint components into a child. Aliases bind the definition and instance."""

    name: str
    components: Sequence[ComponentRef]
    alias: str | None = None
    instance_alias: str | None = None
    position: Point | None = None
    boundaries: Sequence[Boundary | Data] | None = None
    appearance: Data | None = None


class _Source(TypedDict):
    """Wasm manifest identity and module path relative to the project."""

    plugin: str
    version: str
    path: File


class PluginSource(_Source, total=False):
    """New dependency with optional absolute fallback for a moved project."""

    fallback: File


@dataclass(frozen=True)
class WireRef:
    """An existing wire in one sheet of a patch."""

    circuit: CircuitBuilder
    selector: Owner


@dataclass(frozen=True)
class PolylineHandle:
    """Half-open range of raw wire operations in one patch."""

    circuit: CircuitBuilder
    start: int
    stop: int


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
        *,
        guard: Guard | None = None,
        inspect: Sequence[Inspection] | None = None,
        policy: AuthoringPolicy | RoutingPolicy | None = None,
    ) -> None:
        """Bind an unsent patch to project with optional revision guard and policy defaults."""
        self._project = project
        self._dry_run = dry_run
        self._guard = deepcopy(guard)
        self._inspect: list[Inspection] = list(inspect or ())
        if not dry_run and not {"diff", "final"}.intersection(self._inspect):
            self._inspect.append("final")
        self.patch = PatchBuilder(policy=policy)
        self.result = None

    def __exit__(self, exc_type: object, exc: object, traceback: object) -> None:
        """Submit once on clean exit. Propagate Python and host errors to the caller."""
        if exc_type is None:
            self.result = self._project.patch(
                self.patch,
                self._dry_run,
                guard=self._guard,
                inspect=self._inspect,
            )

    def circuit_by_agent_id(self, id: str) -> CircuitBuilder:
        """Select a definition by persistent ID without a lookup."""
        return CircuitBuilder(self.patch, AgentId(id))

    def operation_for(self, error: CliError) -> Data | None:
        """Look up the submitted operation. Check attribution for inferred indices."""
        index = error.details.get("op_index")
        return (
            self.patch.ops[index]
            if type(index) is int and 0 <= index < len(self.patch.ops)
            else None
        )

    def _key(
        self, ref: ComponentRef | WireRef | CircuitBuilder
    ) -> tuple[Owner, str, Owner]:
        sheet = ref if isinstance(ref, CircuitBuilder) else ref.circuit
        if sheet._patch is not self.patch:
            raise ValueError("Reference belongs to another patch.")
        kind = (
            "circuit"
            if isinstance(ref, CircuitBuilder)
            else "wire"
            if isinstance(ref, WireRef)
            else "component"
        )
        return sheet.selector, kind, ref.selector

    def change(self, ref: ComponentRef | CircuitBuilder) -> PatchChange:
        """Get the creation change for a reference created by this batch."""
        if self.result is None:
            raise RuntimeError("The batch has no successful result.")
        return self.result["changes"][self.patch._created[self._key(ref)]]

    def final(self, ref: ComponentRef) -> FinalComponent:
        """Read final geometry by scoped identity, or report extraction or removal."""
        if self.result is None:
            raise RuntimeError("The batch has no successful result.")
        owner, _, key = self._key(ref)
        data = cast(Data, self.result)
        aliases = data["aliases"]
        if isinstance(owner, str):
            owner = aliases[owner][1]
        if isinstance(key, str):
            sheet_id, key = aliases[key]
            if isinstance(owner, int) and sheet_id != owner:
                raise ValueError("Alias belongs to another circuit.")
        for sheet in data["final"]:
            if (owner.value if isinstance(owner, AgentId) else owner) != sheet[
                "agent_id" if isinstance(owner, AgentId) else "circuit"
            ]:
                continue
            owner = sheet["circuit"]
            for part in sheet["components"]:
                if (key.value if isinstance(key, AgentId) else key) == part[
                    "agent_id" if isinstance(key, AgentId) else "id"
                ]:
                    return cast(FinalComponent, {**part, "status": "present"})
            break
        for move in data["moved"]:
            if (
                move["circuit"] == owner
                and (key.value if isinstance(key, AgentId) else key)
                == move["agent_id" if isinstance(key, AgentId) else "id"]
            ):
                return {
                    "status": "moved",
                    "circuit": move["to"][0],
                    "id": move["to"][1],
                }
        return {"status": "removed"}

    def changes_for(
        self, ref: ComponentRef | WireRef | CircuitBuilder | PolylineHandle
    ) -> list[PatchChange]:
        """Return emitted changes for this selector or polyline in operation order."""
        if self.result is None:
            raise RuntimeError("The batch has no successful result.")
        if isinstance(ref, PolylineHandle):
            self._key(ref.circuit)
            return self.result["changes"][ref.start : ref.stop]
        return [
            self.result["changes"][i]
            for i in self.patch._related.get(self._key(ref), [])
        ]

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

    selector: Owner

    def __init__(self, patch: PatchBuilder, selector: Owner) -> None:
        """Bind a low-level patch to a circuit ID or local alias. Usually use batch.circuit."""
        self._patch = patch
        self.selector = selector

    def component(self, selector: Selector) -> ComponentRef:
        """Reference an existing numeric ID or batch alias, e.g. circuit.component(3)[0]."""
        return ComponentRef(self, selector)

    def by_agent_id(self, id: str) -> ComponentRef:
        """Reference a component by its persistent ID."""
        return ComponentRef(self, AgentId(id))

    def wire(self, *, id: int | None = None, agent_id: str | None = None) -> WireRef:
        """Reference a wire using one numeric or persistent ID."""
        if (id is None) == (agent_id is None):
            raise ValueError("Supply one wire ID.")
        return WireRef(self, id if id is not None else AgentId(cast(str, agent_id)))

    def endpoint(self, net_endpoint: NetEndpoint) -> PortRef:
        """Use a netlist terminal's exact routing name on this sheet."""
        return self.by_agent_id(net_endpoint["agent_id"])[net_endpoint["routing_port"]]

    def _target(self, ref: ComponentRef | WireRef) -> Data:
        if (
            ref.circuit._patch is not self._patch
            or ref.circuit.selector != self.selector
        ):
            raise ValueError("Component belongs to another circuit or patch.")
        return _selector(ref.selector)

    def _endpoint(self, ref: PortRef) -> Data:
        return {**self._target(ref.component), "port": ref.port}

    def _endpoints(self, net: Net) -> list[Data]:
        ports = net.endpoints if isinstance(net, NetSpec) else net
        return [self._endpoint(port) for port in ports]

    def _add(
        self,
        kind: str,
        at: Position,
        alias: str | None,
        properties: Data,
        **target: Any,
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
        at: Position,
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
        target: CircuitBuilder | Owner,
        at: Position,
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
        if isinstance(target, AgentId):
            key = "circuit_agent_id"
            target = target.value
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
        at: Position,
        *,
        label: str | None = None,
        props: Mapping[str, str] | None = None,
        facing: Facing | None = None,
        font: Mapping[str, object] | None = None,
        color: Sequence[int] | None = None,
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
            facing=facing,
            font=font,
            color=color,
            version=version,
            plugin=plugin if isinstance(plugin, str) else None,
            source=None if isinstance(plugin, str) else dict(plugin),
        )
        return self.component(alias)

    def write_rom(
        self,
        ref: ComponentRef,
        *,
        address: int,
        mode: Literal["overlay", "replace"],
        words: Sequence[int | str] | None = None,
        hex_path: File | None = None,
    ) -> None:
        """Write explicit document words, preserving unspecified addresses in overlay mode."""
        self._patch.write_rom(
            ref,
            address=address,
            mode=mode,
            words=words,
            hex_path=hex_path,
            circuit=self.selector,
        )

    def edit_pla(
        self, ref: ComponentRef, *, cells: Sequence[Mapping[str, object]]
    ) -> None:
        """Edit individual input or output cells, indexed from zero."""
        self._patch.edit_pla(ref, cells=cells, circuit=self.selector)

    def program_pla(
        self,
        ref: ComponentRef,
        *,
        inputs: int,
        terms: int,
        outputs: int,
        input_plane: Sequence[Sequence[str]],
        output_plane: Sequence[Sequence[bool]],
    ) -> None:
        """Set both term-major planes and dimensions in one update."""
        self._patch.program_pla(
            ref,
            inputs=inputs,
            terms=terms,
            outputs=outputs,
            input_plane=input_plane,
            output_plane=output_plane,
            circuit=self.selector,
        )

    def set_label(
        self,
        text: str | None = None,
        *,
        up: Facing | None = None,
        font: Mapping[str, object] | None = None,
        color: RGB | None = None,
    ) -> None:
        """Change the circuit label, preserving omitted style fields."""
        self._patch.set_label(
            text, up=up, font=font, color=color, circuit=self.selector
        )

    def move(self, ref: ComponentRef, at: Position) -> None:
        """Move a component and let the host reroute surviving connections."""
        self._patch.move_component(at, circuit=self.selector, **self._target(ref))

    def update(self, ref: ComponentRef, props: Mapping[str, object]) -> None:
        """Update a group of component properties together."""
        self._patch.update_component(props, circuit=self.selector, **self._target(ref))

    def update_plugin(
        self,
        ref: ComponentRef,
        *,
        props: Mapping[str, str] | None = None,
        label: str | None = None,
        facing: Facing | None = None,
        font: Mapping[str, object] | None = None,
        color: Sequence[int] | None = None,
    ) -> None:
        """Update plugin properties or document styling."""
        self._patch.update_plugin(
            props,
            circuit=self.selector,
            label=label,
            facing=facing,
            font=font,
            color=color,
            **self._target(ref),
        )

    def remove(self, ref: ComponentRef) -> None:
        """Remove one selected component."""
        self._patch.remove_component(circuit=self.selector, **self._target(ref))

    def remove_wire(self, wire: WireRef | int) -> None:
        """Remove a wire by a scoped reference or numeric ID."""
        ref = self.wire(id=wire) if isinstance(wire, int) else wire
        self._patch.remove_wire(circuit=self.selector, **self._target(ref))

    def reset_appearance(self) -> None:
        """Restore the default symbol without moving parent wires."""
        self._patch.reset_appearance(self.selector)

    def _boundaries(
        self, choices: Sequence[Boundary | Data] | None
    ) -> list[Data] | None:
        if choices is None:
            return None
        result: list[Data] = []
        for b in choices:
            if isinstance(b, Boundary):
                result.append(
                    _supplied(
                        endpoint=self._endpoint(b.endpoint),
                        label=b.label,
                        pin_at=b.pin_at,
                        symbol_at=b.symbol_at,
                        inside_guide=b.inside_guide,
                        outside_guide=b.outside_guide,
                        bits=b.bits,
                        output=b.output,
                    )
                )
            else:
                item = b.copy()
                if isinstance(item.get("endpoint"), PortRef):
                    item["endpoint"] = self._endpoint(item["endpoint"])
                result.append(item)
        return result

    def extract(
        self,
        name: str,
        refs: Sequence[ComponentRef],
        *,
        alias: str | None = None,
        instance_alias: str | None = None,
        boundaries: Sequence[Boundary | Data] | None = None,
        appearance: Data | None = None,
        position: Point | None = None,
        fallback: RouteFallback | None = None,
        intent: Intent | None = None,
        policy: RoutingPolicy | None = None,
    ) -> CircuitBuilder:
        """Extract the selection and return its new definition for subsequent edits."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.extract_subcircuit(
            name,
            [self._target(ref) for ref in refs],
            circuit=self.selector,
            alias=alias,
            instance_alias=instance_alias,
            boundaries=self._boundaries(boundaries),
            appearance=appearance,
            position=position,
            fallback=fallback,
            intent=intent,
            policy=policy,
        )
        return CircuitBuilder(self._patch, alias)

    def rename(self, name: str) -> None:
        """Rename this definition."""
        self._patch.rename_circuit(name, self.selector)

    def delete_definition(self) -> None:
        """Delete this definition subject to host reference checks."""
        self._patch.remove_circuit(self.selector)

    def set_main(self) -> None:
        """Select this definition as main."""
        self._patch.set_main_circuit(self.selector)

    def add_wire(self, start: Position, end: Position) -> None:
        """Add one raw orthogonal segment without routing or obstacle checks."""
        self._patch.add_wire(start, end, circuit=self.selector)

    def add_polyline(
        self, points: Sequence[Point], *, corner: Literal["hv", "vh"] = "hv"
    ) -> PolylineHandle:
        """Join at least two points with raw wires. Use hv or vh for elbows. Skip repeats."""
        if len(points) < 2:
            raise ValueError("A polyline requires at least two points.")
        if corner not in ("hv", "vh"):
            raise ValueError("A polyline corner must be 'hv' or 'vh'.")
        start = len(self._patch.ops)
        for (x, y), (u, v) in pairwise(points):
            if (x, y) == (u, v):
                continue
            if x == u or y == v:
                self.add_wire((x, y), (u, v))
            else:
                elbow = (u, y) if corner == "hv" else (x, v)
                self.add_wire((x, y), elbow)
                self.add_wire(elbow, (u, v))
        return PolylineHandle(self, start, len(self._patch.ops))

    def connect(
        self,
        src: PortRef,
        dst: PortRef,
        *,
        fallback: RouteFallback | None = None,
        style: RouteStyle = "auto",
        name: str | None = None,
        intent: Intent | None = None,
        policy: RoutingPolicy | None = None,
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
            name=name,
            intent=intent,
            policy=policy,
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
        style: RouteStyle = "auto",
        name: str | None = None,
        intent: Intent | None = None,
        policy: RoutingPolicy | None = None,
        tunnel_name: str | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        route_mode: RouteMode | None = None,
        root: PortRef | None = None,
        taps: Sequence[Tap] | None = None,
        allow_reverse: bool | None = None,
        name_mode: Literal["automatic", "exact"] | None = None,
        hard_limits: HardLimits | None = None,
        explain: bool | None = None,
        corner: RouteCorner | None = None,
    ) -> None:
        """Connect 2–64 terminals along an optional trunk. Waypoints require two terminals."""
        self._patch.connect_net(
            self._endpoints(endpoints),
            root=self._endpoint(root) if root else None,
            taps=self._taps(taps),
            allow_reverse=allow_reverse,
            name_mode=name_mode,
            hard_limits=hard_limits,
            explain=explain,
            circuit=self.selector,
            fallback=fallback,
            style=style,
            name=name,
            intent=intent,
            policy=policy,
            tunnel_name=tunnel_name,
            waypoints=waypoints,
            trunk=trunk,
            route_mode=route_mode,
            corner=corner,
        )

    def update_appearance(
        self, *, bindings: Sequence[AppearancePort], preserve_artwork: bool = True
    ) -> None:
        """Update exact positions in drawing coordinates without replacing artwork."""
        self._patch.update_appearance(
            self.selector,
            bindings=[
                _supplied(
                    pin=self._target(b.pin),
                    position=b.position,
                    side=b.side,
                    offset=b.offset,
                )
                for b in bindings
            ],
            preserve_artwork=preserve_artwork,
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
        require_all_pins: bool | None = None,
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
            require_all_pins=require_all_pins,
            ports=placements,
        )

    def layout(
        self,
        nets: Sequence[Net] | None = None,
        pinned: Sequence[ComponentRef] | None = None,
        config: LayoutConfig = LayoutConfig(),
        *,
        columns: Sequence[Sequence[ComponentRef]] | None = None,
        keep_facing: Sequence[ComponentRef] | None = None,
    ) -> None:
        """Place components from logical nets or current connectivity. Pinned bodies keep their positions."""
        self._patch.layout_circuit(
            self.selector,
            None if nets is None else [self._endpoints(net) for net in nets],
            pinned=None if pinned is None else [self._target(c) for c in pinned],
            columns=None
            if columns is None
            else [[self._target(c) for c in col] for col in columns],
            keep_facing=None
            if keep_facing is None
            else [self._target(c) for c in keep_facing],
            **asdict(config),
        )

    def _taps(self, taps: Sequence[Tap] | None) -> list[Data] | None:
        return (
            None
            if taps is None
            else [{"endpoint": self._endpoint(t.endpoint), "at": t.at} for t in taps]
        )

    def route_nets(
        self,
        nets: Sequence[Net],
        policy: RoutingPolicy | None = None,
        *,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        intent: Intent | None = None,
    ) -> None:
        """Route endpoint lists or NetSpecs together. A supplied policy overrides the batch default."""
        requests: list[Data] = []
        for net in nets:
            request: Data = {"endpoints": self._endpoints(net)}
            if isinstance(net, NetSpec):
                request.update(
                    _supplied(
                        name=net.name,
                        style=net.style,
                        root=self._endpoint(net.root) if net.root else None,
                        taps=self._taps(net.taps),
                        allow_reverse=net.allow_reverse,
                        name_mode=net.name_mode,
                        hard_limits=net.hard_limits,
                    )
                )
                request.update(
                    _guide_fields(net.waypoints, net.trunk, net.route_mode, net.corner)
                )
            requests.append(request)
        self._patch.route_nets(
            self.selector, requests, policy, intent=intent, order=order, explain=explain
        )

    def partition(
        self,
        groups: Sequence[PartitionGroup] | None = None,
        policy: AuthoringPolicy | None = None,
        name_prefix: str | None = None,
        *,
        intent: Intent | None = None,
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
                    boundaries=self._boundaries(g.boundaries),
                    appearance=g.appearance,
                    position=g.position,
                )
                for g in groups
            ]
        )
        self._patch.auto_partition(
            self.selector, selections, policy, name_prefix, intent=intent
        )


class _TargetStep(TypedDict):
    """Operation target."""

    target: Watch


class KnownInput(_TargetStep):
    """Drive a known value."""

    value: int


class UnknownInput(_TargetStep):
    """Release an input as unknown."""

    unknown: Literal[True]


InputStep: TypeAlias = KnownInput | UnknownInput


class _ActionFields(TypedDict, total=False):
    """Optional plugin action argument."""

    argument: str


class ActionStep(_TargetStep, _ActionFields):
    """Invoke one action on a root plugin."""

    action: str


class _Address(TypedDict, total=False):
    """Optional first address, default zero."""

    address: int


class WordWrite(_TargetStep, _Address):
    """Write consecutive RAM words."""

    words: Sequence[int | str]


class FillWrite(_TargetStep, _Address):
    """Fill a RAM range."""

    fill: int | str
    count: int


class ClearWrite(_TargetStep):
    """Clear all RAM words."""

    clear: Literal[True]


class HexWrite(_TargetStep):
    """Replace RAM with a hex image."""

    hex_path: File


MemoryWriteStep: TypeAlias = WordWrite | FillWrite | ClearWrite | HexWrite
MemoryStep: TypeAlias = MemoryWriteStep


class _Message(TypedDict, total=False):
    """Optional assertion failure message."""

    message: str


class MemoryAssertStep(_TargetStep, _Address, _Message):
    """Compare consecutive memory words."""

    words: Sequence[int | str]


class _RunFields(TypedDict, total=False):
    """Early stop and opt-in deadline enforcement."""

    until: Condition
    require_match: bool


class RunStep(_RunFields):
    """Advance at most ticks. A required predicate must match before or at the limit."""

    ticks: int


Comparison: TypeAlias = Literal["eq", "ne", "lt", "le", "gt", "ge"]
SignalTest: TypeAlias = Literal["has_x", "has_e", "is_known"]


class ComparisonAssertion(_TargetStep, _Message):
    """Compare a signal against an operand."""

    op: Comparison
    value: int | str


class StateAssertion(_TargetStep, _Message):
    """Check a signal without an operand."""

    op: SignalTest


Assertion: TypeAlias = ComparisonAssertion | StateAssertion


class CountStep(TypedDict, total=False):
    """Positive repetition count, default one."""

    count: int


class EmptyStep(TypedDict):
    """Operation with no options."""


SetInputOp = TypedDict("SetInputOp", {"set_input": InputStep})
PluginActionOp = TypedDict("PluginActionOp", {"plugin_action": ActionStep})
MemoryWriteOp = TypedDict("MemoryWriteOp", {"memory_write": MemoryWriteStep})
StepOp = TypedDict("StepOp", {"step": CountStep})
SettleOp = TypedDict("SettleOp", {"settle": EmptyStep})
TickOp = TypedDict("TickOp", {"tick": CountStep})
RunOp = TypedDict("RunOp", {"run": RunStep})
AssertOp = TypedDict("AssertOp", {"assert": Assertion})
AssertMemoryOp = TypedDict("AssertMemoryOp", {"assert_memory": MemoryAssertStep})
ResetOp = TypedDict("ResetOp", {"reset": EmptyStep})
TestStep: TypeAlias = (
    SetInputOp
    | PluginActionOp
    | MemoryWriteOp
    | StepOp
    | SettleOp
    | TickOp
    | RunOp
    | AssertOp
    | AssertMemoryOp
    | ResetOp
)


class step:
    """Construct plain test step mappings without executing or submitting them."""

    @staticmethod
    def run(
        ticks: int, *, until: Condition | None = None, require_match: bool | None = None
    ) -> RunOp:
        """Stop early on a predicate. Set require_match to fail on timeout."""
        if require_match and until is None:
            raise ValueError("require_match requires until.")
        return {
            "run": cast(
                RunStep,
                _supplied(ticks=ticks, until=until, require_match=require_match),
            )
        }

    @staticmethod
    def tick(count: int = 1) -> TickOp:
        """Advance clock ticks."""
        return {"tick": {"count": count}}

    @staticmethod
    def step(count: int = 1) -> StepOp:
        """Advance pending propagation batches."""
        return {"step": {"count": count}}

    @staticmethod
    def settle() -> SettleOp:
        """Propagate to a settled boundary."""
        return {"settle": {}}

    @staticmethod
    def reset() -> ResetOp:
        """Reset the isolated runtime."""
        return {"reset": {}}

    @staticmethod
    def set_input(
        target: Watch, value: int | None = None, *, unknown: bool | None = None
    ) -> SetInputOp:
        """Drive a known integer or explicitly request unknown."""
        if (value is None and unknown is not True) or (
            value is not None and unknown is not None
        ):
            raise ValueError("Supply value or unknown=True.")
        return {
            "set_input": cast(
                InputStep, _supplied(target=target, value=value, unknown=unknown)
            )
        }

    @staticmethod
    def plugin_action(
        target: Watch, action: str, argument: str | None = None
    ) -> PluginActionOp:
        """Apply a plugin action."""
        return {
            "plugin_action": cast(
                ActionStep, _supplied(target=target, action=action, argument=argument)
            )
        }

    @staticmethod
    def memory_write(
        target: Watch,
        *,
        address: int | None = None,
        words: Sequence[int | str] | None = None,
        fill: int | str | None = None,
        count: int | None = None,
        clear: bool | None = None,
        hex_path: File | None = None,
    ) -> MemoryWriteOp:
        """Write words, fill a range, clear RAM or load a hex file."""
        if (
            sum(x is not None for x in (words, fill, clear, hex_path)) != 1
            or (count is None) != (fill is None)
            or clear is False
            or (address is not None and words is None and fill is None)
        ):
            raise ValueError(
                "Choose words, fill with count, clear=True or hex_path. Only words and fill accept address."
            )
        return {
            "memory_write": cast(
                MemoryWriteStep,
                _supplied(
                    target=target,
                    address=address,
                    words=words,
                    fill=fill,
                    count=count,
                    clear=clear,
                    hex_path=hex_path,
                ),
            )
        }

    @staticmethod
    def assert_signal(
        target: Watch,
        op: Comparison | SignalTest,
        value: int | str | None = None,
        *,
        message: str | None = None,
    ) -> AssertOp:
        """Compare a signal or check whether it contains X or E or is known."""
        if (op in ("eq", "ne", "lt", "le", "gt", "ge")) != (value is not None):
            raise ValueError("Only comparisons require a value.")
        return {
            "assert": cast(
                Assertion, _supplied(target=target, op=op, value=value, message=message)
            )
        }

    @staticmethod
    def assert_memory(
        target: Watch,
        words: Sequence[int | str],
        *,
        address: int | None = None,
        message: str | None = None,
    ) -> AssertMemoryOp:
        """Check RAM or ROM words starting at the supplied address."""
        return {
            "assert_memory": cast(
                MemoryAssertStep,
                _supplied(target=target, words=words, address=address, message=message),
            )
        }


class _Steps(TypedDict):
    """Every batch case supplies its own ordered operations."""

    steps: Sequence[TestStep]


class TestCase(_Steps, total=False):
    """Named steps for batch(), optionally seeded from a settled checkpoint."""

    explain_on_failure: bool | ExplanationOptions
    name: str
    checkpoint: str
    circuit: Selector
    reset: bool
    auto_settle: bool
    setup: Sequence[TestStep | Data]
    trace_window: int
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

    def explain(
        self,
        target: Watch,
        *,
        bits: Sequence[int] | None = None,
        path: Sequence[Selector] | None = None,
        max_depth: int = 12,
        max_nodes: int = 128,
    ) -> SignalExplanation:
        """Trace committed LSB-indexed bits without settling. Possible inputs are structural evidence."""
        return cast(
            SignalExplanation,
            self._call(
                "explain",
                target=target,
                bits=bits,
                path=path,
                max_depth=max_depth,
                max_nodes=max_nodes,
            ),
        )

    def state(
        self,
        watch: Sequence[Watch] | None = None,
        path: Sequence[Selector] | None = None,
        *,
        observe: Mapping[str, object] | None = None,
    ) -> SimStateResult:
        """Read a full state or compact ordered watch values, e.g. state(watch=["Y"]).

        A path of up to 32 instance selectors starts at the simulation root.
        """
        return cast(
            SimStateResult, self._call("state", watch=watch, path=path, observe=observe)
        )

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

    def settle(
        self,
        *,
        observe: Mapping[str, object] | None = None,
        report: bool = False,
        path: Sequence[Selector] | None = None,
    ) -> ControlResult:
        """Propagate pending changes to convergence and return the resulting state."""
        return cast(
            ControlResult,
            self._call("settle", observe=observe, report=report or None, path=path),
        )

    def step(
        self,
        *,
        observe: Mapping[str, object] | None = None,
        report: bool = False,
        path: Sequence[Selector] | None = None,
    ) -> ControlResult:
        """Advance one Stable batch and inspect state.pending_count."""
        return cast(
            ControlResult,
            self._call("step", observe=observe, report=report or None, path=path),
        )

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
        trace_window: int | None = None,
        include_state: bool = False,
        state_scope: Literal["root", "selected"] = "root",
        observe: Mapping[str, object] | None = None,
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
                trace_window=trace_window,
                include_state=include_state,
                state_scope=state_scope,
                observe=observe,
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
        explain_on_failure: bool | ExplanationOptions | None = None,
        trace_window: int | None = None,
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
                explain_on_failure=explain_on_failure,
                trace_window=trace_window,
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
        explain_on_failure: bool | ExplanationOptions | None = None,
        trace_window: int | None = None,
        results: Literal["all", "failures"] | None = None,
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
                explain_on_failure=explain_on_failure,
                trace_window=trace_window,
                results=results,
            ),
        )

    def truth_table(
        self,
        circuit: Selector | None = None,
        *,
        fixed_inputs: Vector | None = None,
        vectors: Sequence[Vector] | None = None,
        limit: int | None = None,
        rows: Literal["all", "abnormal"] = "all",
        issues: Sequence[Literal["x", "e"]] = ("x", "e"),
    ) -> TruthTableResult:
        """Enumerate binary combinations or evaluate supplied vectors without touching live state.

        Expansion defaults to 1024 rows. Explicit vectors bypass limit and have a separate 4096 cap. Read rows[i]["outputs"] by column name.
        """
        return cast(
            TruthTableResult,
            self._call(
                "truth_table",
                circuit=circuit,
                fixed_inputs=fixed_inputs,
                vectors=vectors,
                rows=rows,
                issues=issues,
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
        match: Literal["auto", "labels", "order", "explicit"] = "auto",
        pin_map: Mapping[str, object] | None = None,
        max_counterexamples: int | None = None,
    ) -> EquivalenceResult:
        """Compare combinational definitions, optionally against another file.

        Exhaust up to 16 free bits, else use up to 262144 random samples plus deterministic vectors.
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
                    match=match,
                    pin_map=pin_map,
                    max_counterexamples=max_counterexamples,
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
