"""Synchronous Python 3.10+ client for slew-cli.

Use 'with managed() as ctx' under 'slew-cli run' and ctx.client.create(path),
or 'with Client(binary=...) as client' for a standalone process. Make one call
at a time per client. Tool failures raise CliError. Close projects before clients.
"""

from __future__ import annotations

import json
import math
import os
import socket
import subprocess
from collections.abc import Mapping, Sequence
from contextlib import AbstractContextManager
from copy import deepcopy
from dataclasses import dataclass, field, replace
from heapq import heapify, heappop, heappush
from io import BufferedRWPair
from itertools import pairwise
from pathlib import Path
from time import perf_counter
from types import MappingProxyType
from typing import IO, Any, Literal, TypeAlias, TypedDict, cast, get_args, overload

JsonValue: TypeAlias = (
    bool | int | float | str | None | list["JsonValue"] | dict[str, "JsonValue"]
)
JsonObject: TypeAlias = dict[str, JsonValue]
File: TypeAlias = str | Path
Point: TypeAlias = tuple[int, int] | list[int]
Region: TypeAlias = tuple[Point, Point] | list[Point]
SnapshotDetail: TypeAlias = Literal["full", "topology", "summary"]
RGB: TypeAlias = tuple[int, int, int] | list[int]
RGBA: TypeAlias = tuple[int, int, int, int] | list[int]
Color: TypeAlias = RGB | RGBA
Selector: TypeAlias = int | str
Facing: TypeAlias = Literal["east", "west", "north", "south"]
SplitAppearance: TypeAlias = Literal["left", "right", "center", "legacy"]
BitOrder: TypeAlias = Literal["ascending", "descending"]
ReductionOp: TypeAlias = Literal["and", "or", "nand", "nor", "xor", "xnor"]
LedBarOrder: TypeAlias = Literal["msb_first", "lsb_first"]
HexDigits: TypeAlias = Literal[1, 2, 3, 4, 5, 6, 7, 8]
BreakpointMode: TypeAlias = Literal["trigger", "assert_equal"]
CalloutElbow: TypeAlias = Literal["straight", "hv", "vh"]
CalloutArrow: TypeAlias = Literal["end", "both", "none"]
OrientationField: TypeAlias = Literal["facing", "label_facing", "appearance", "top_right"]
LabelPolicy: TypeAlias = Literal["hard", "soft"]
RouteQuality: TypeAlias = Literal["legacy", "tidy"]
LabelAvoidance: TypeAlias = Literal["none", "estimated", "measured"]
BundleAxis: TypeAlias = Literal["vertical", "horizontal"]
BundleMode: TypeAlias = Literal["manhattan", "direct"]
AlignEdge: TypeAlias = Literal["anchor", "min", "center", "max"]
DistributeMode: TypeAlias = Literal["pitch", "gap"]
KeepoutRect: TypeAlias = Region
LabelMode: TypeAlias = Literal["estimated", "measured"]
LabelSource: TypeAlias = Literal["core_estimate", "renderer_measured"]
LabelKind: TypeAlias = Literal[
    "label", "text", "internal", "pla_internal", "width_caption",
    "callout_badge", "slice_range", "reduction_op", "actual_caption",
    "expected_caption", "enable_caption",
    "frame_badge", "branch_caption", "branch_index", "interface_text", "plugin_text",
]
TextScope: TypeAlias = Literal["document", "static"]
MetricsLabels: TypeAlias = Literal["none", "estimated", "measured"]
NetSelection: TypeAlias = Literal["top10", "all"]
NetSort: TypeAlias = Literal[
    "span", "wire_length", "bends", "backtracks", "forward_backtracks",
    "non_normal_departures", "detour_ratio", "length_over_span",
]
PortRole: TypeAlias = Literal["input", "output", "bidirectional"]
SeedDirectionCase: TypeAlias = Literal["lowercase", "display"]
ThemeMode: TypeAlias = Literal["light", "dark"]
ColorScheme: TypeAlias = Literal[
    "default", "ayu", "gruvbox", "nord", "catppuccin", "solarized"
]
Language: TypeAlias = Literal["en", "zh-CN"]
TunnelPolicy: TypeAlias = Literal[
    "never", "explicit", "blocked", "global_only", "congested", "auto"
]
RoutingPreset: TypeAlias = Literal["compact", "balanced", "low_crossing", "zero_tunnel"]
TapSearch: TypeAlias = Literal["reject", "bounded"]
WireAction: TypeAlias = Literal["reject", "keep_coordinates", "clear"]
LayoutConnectivity: TypeAlias = Literal["physical", "explicit", "none", "contacts_only"]
LayoutText: TypeAlias = Literal["keep", "header", "flow"]
FanoutMode: TypeAlias = Literal["flow", "nearby", "nearby_or_flow"]
RouteStyle: TypeAlias = Literal["auto", "wire", "tunnel"]
RouteMode: TypeAlias = Literal["guided", "direct"]
SynthesisStyle: TypeAlias = Literal["standard", "compact"]
SynthesisBasis: TypeAlias = Literal["standard", "nand"]
SynthesisForm: TypeAlias = Literal["sop", "pos"]
SynthesisCell: TypeAlias = Literal[0, 1, "0", "1", "x", "X", "-"]
SynthesisTable: TypeAlias = Mapping[str, str | Sequence[SynthesisCell]]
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
    "Bit Slice",
    "Breakpoint",
    "Buffer",
    "Button",
    "Callout",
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
    "Frame",
    "Ground",
    "Hex Digit Display",
    "J-K Flip-Flop",
    "Joystick",
    "Keyboard",
    "LED",
    "LED Bar",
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
    "Reduction Gate",
    "Register",
    "Reset Pulse",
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


def color_rgba(color: Color, alpha: int = 255) -> tuple[int, int, int, int]:
    """Validate byte channels and supply alpha only for a three-channel color."""
    if len(color) not in (3, 4):
        raise ValueError("Expected three RGB or four RGBA channels.")
    for channel in (*color, alpha):
        if type(channel) is not int or not 0 <= channel <= 255:
            raise ValueError("Color channels must be integers from 0 to 255.")
    r, g, b, *opacity = color
    return r, g, b, opacity[0] if opacity else alpha


def color_rgb(color: Color) -> tuple[int, int, int]:
    """Validate all channels and drop alpha for a symbol or circuit label."""
    r, g, b, _ = color_rgba(color)
    return r, g, b


def snap_coord(value: int | float, step: int = 10) -> int:  # noqa: PYI041
    """Round to the nearest grid line, with halfway points away from zero."""
    if type(step) is not int or step <= 0:
        raise ValueError("Grid step must be a positive integer.")
    if type(value) is not int and (type(value) is not float or not math.isfinite(value)):
        raise ValueError("Expected a finite coordinate.")
    units, remainder = divmod(abs(value), step)
    snapped = (int(units) + (2 * remainder >= step)) * step
    return -snapped if value < 0 else snapped


def snap_point(point: Point | tuple[float, float], step: int = 10) -> tuple[int, int]:
    """Snap both world coordinates to the same grid."""
    x, y = point
    return snap_coord(x, step), snap_coord(y, step)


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


class _PortIdentity(TypedDict, total=False):
    """Splitter source bits or a subcircuit's local definition Pin ID."""

    source_bits: list[int]
    pin: int


class _Port(_PortIdentity):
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


class SummaryPlugin(TypedDict):
    """Plugin module and tool identifiers in a summary."""

    id: str
    version: str
    tool: str


class PluginIdentity(SummaryPlugin):
    """Module ID and version plus the selected tool ID and name."""

    name: str


class PluginInfo(PluginIdentity):
    """Plugin instance identity and string properties persisted in the document."""

    properties: dict[str, str]


class _AnnotationFields(TypedDict, total=False):
    """Base annotation metadata. Opaque annotations reserve routing space."""

    category: str
    annotation: bool
    rotatable: bool
    opaque: bool


class _Orientation(TypedDict, total=False):
    """Configured fields that depend on the component family."""

    input_bits: int
    fanout: int
    appearance: SplitAppearance
    bit_order: BitOrder
    mapping: list[int | None]
    label_facing: Facing | Literal["center"]
    top_right: bool


class _GeometrySource(_AnnotationFields, _Orientation, total=False):
    """Additional identity for a Wasm tool or a circuit definition."""

    captions: list[LabelItem]
    plugin: PluginIdentity
    circuit_id: int
    circuit_name: str


class ComponentGeometry(_GeometrySource):
    """Bounds relative to [0, 0]. Add anchor_offset to a desired top left to place."""

    kind: BuiltinKind | str
    facing: Facing
    bounds: list[list[int]]
    label_source: LabelSource
    label_bounds: list[list[int]] | None
    visual_bounds: list[list[int]]
    visual_size: list[int]
    size: list[int]
    anchor_offset: list[int]
    ports: list[ComponentGeometryPort]


class GeometryPeer(TypedDict):
    """A terminal and its target in coordinates relative to the component anchor."""

    port: int
    target: Point


class GeometryVariant(ComponentGeometry, total=False):
    """One valid configuration with optional Manhattan distance and order estimates."""

    current: bool
    peer_distance: int
    ordering_inversions: int
    label_opposite_escape: bool


class GeometryVariants(TypedDict):
    """The requested configuration comes first, followed by unlocked alternatives."""

    variants: list[GeometryVariant]


_PropertyConstraints = TypedDict(
    "_PropertyConstraints",
    {
        "description": str,
        "default": JsonValue,
        "enum": list[str] | list[int],
        "minimum": int,
        "maximum": int,
        "const": int,
        "nullable": bool,
        "minLength": int,
        "maxLength": int,
        "pattern": str,
        "minItems": int,
        "maxItems": int,
        "additionalProperties": bool,
        "x-maxUtf8Bytes": int,
        "x-addressBits": str,
        "x-wordBits": str,
        "x-strictlyIncreasingIndex": int,
        "x-columns": str,
        "x-rows": str,
    },
    total=False,
)


class _PropertyType(_PropertyConstraints):
    """Every property schema declares a JSON type or a list of allowed types."""

    type: str | list[str]


class PropertySchema(_PropertyType, total=False):
    """Recursive constraints on built-in array elements and object fields."""

    items: PropertySchema
    prefixItems: list[PropertySchema]
    properties: dict[str, PropertySchema]


class ConditionalPorts(TypedDict):
    """Port names in index order when these properties override the defaults."""

    when: JsonObject
    ports: list[str]


class _CatalogSource(_AnnotationFields, total=False):
    """Built-in behavior and default geometry or plugin requirements."""

    behavior: str
    ports: list[ComponentGeometryPort]
    conditional_ports: list[ConditionalPorts]
    requires_plugin_source: bool
    description: str


class CatalogKind(_CatalogSource):
    """A canonical component name, aliases and writable property schemas."""

    name: BuiltinKind | str
    aliases: list[str]
    addable: bool
    editable: bool
    requires_circuit_id: bool
    properties: dict[str, PropertySchema]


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


class HexBytesValidator(TypedDict):
    """Check complete hex byte pairs before calling a tool."""

    type: Literal["hex_bytes"]
    max_bytes: int
    allow_whitespace: bool


class NonEmptyValidator(TypedDict):
    """Bound a nonblank argument by its UTF-8 length."""

    type: Literal["non_empty"]
    max_bytes: int


class ChoiceValidator(TypedDict):
    """Accept one declared argument string."""

    type: Literal["choice"]
    values: list[str]


class IntegerRangeValidator(TypedDict):
    """Accept a decimal integer between inclusive bounds."""

    type: Literal["integer_range"]
    min: int
    max: int


class KeyboardInputEventValidator(TypedDict):
    """Require a JSON keyboard InputEvent."""

    type: Literal["keyboard_input_event"]


ActionValidator: TypeAlias = (
    HexBytesValidator
    | NonEmptyValidator
    | ChoiceValidator
    | IntegerRangeValidator
    | KeyboardInputEventValidator
)


class _ActionMeta(TypedDict, total=False):
    """Optional fields declared by the module catalog."""

    action_id: str
    description: str
    validator: ActionValidator | None
    example: str | None


class PluginToolAction(_ActionMeta):
    """A tool action and its optional argument description."""

    id: str
    label: str
    argument: str | None


class _TextInput(TypedDict, total=False):
    """Present when a keyboard accepts text events."""

    text: Literal[True]


KeyboardSpecialKey: TypeAlias = Literal[
    "Enter", "Backspace", "Tab", "Escape", "Delete", "Home", "End",
    "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
]
KeyboardCtrlKey: TypeAlias = Literal[
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M",
    "N", "O", "P", "Q", "R", "S", "T", "U", "V", "W", "X", "Y", "Z",
]


def keyboard_text(text: str) -> str:
    """Encode a committed text InputEvent for a plugin that accepts text."""
    if not isinstance(text, str) or not 1 <= len(text.encode()) <= 256 or "\0" in text:
        raise ValueError("Keyboard text requires 1 to 256 UTF-8 bytes without NUL.")
    return json.dumps({"type": "text", "text": text}, ensure_ascii=False, separators=(",", ":"))


def keyboard_special(key: KeyboardSpecialKey) -> str:
    """Encode a special key such as Enter or ArrowLeft."""
    if key not in get_args(KeyboardSpecialKey):
        raise ValueError(f"Unknown special key {key!r}.")
    return json.dumps({"type": "special", "key": key}, separators=(",", ":"))


def keyboard_ctrl(key: KeyboardCtrlKey) -> str:
    """Encode Ctrl plus an uppercase letter A through Z."""
    if key not in get_args(KeyboardCtrlKey):
        raise ValueError("Ctrl requires a letter from A to Z.")
    return json.dumps({"type": "ctrl", "key": key}, separators=(",", ":"))


class KeyboardBinding(_TextInput):
    """Keyboard action and supported keys declared by the plugin."""

    action: str
    keys: list[str]


class _ToolInteraction(TypedDict, total=False):
    """Keyboard binding when the tool declares one."""

    keyboard: KeyboardBinding


class PluginToolInfo(_ToolInteraction):
    """Unrotated manifest geometry and interactions in a resolved snapshot."""

    id: str
    name: str
    bounds: list[list[int]]
    size: list[int]
    ports: list[PluginToolPort]
    actions: list[PluginToolAction]


class _PluginProperty(TypedDict):
    """Property label and encoded default supplied by a Wasm tool."""

    label: str
    default: str


class BooleanProperty(_PluginProperty):
    """Property accepting true or false."""

    type: Literal["boolean"]


class IntegerProperty(_PluginProperty):
    """Property accepting a bounded integer."""

    type: Literal["integer"]
    minimum: int
    maximum: int


class ChoiceProperty(_PluginProperty):
    """Property accepting one of the listed wire strings."""

    type: Literal["choice"]
    values: list[str]


class _WireProperty(TypedDict):
    """Plugin property values travel as strings."""

    type: Literal["string"]
    default: str


class EnumWireProperty(_WireProperty):
    """Allowed encodings for a boolean or choice."""

    enum: list[str]


_IntegerRange = TypedDict("_IntegerRange", {"x-minimum": int, "x-maximum": int})


class IntegerWireProperty(_WireProperty, _IntegerRange):
    """Encoded integer constraints and inclusive numeric range."""

    pattern: str
    maxLength: int


class RegisterMeta(TypedDict):
    """A tool register in its module-defined address units."""

    offset: str
    name: str
    access: Literal["r", "w", "rw"]
    description: str
    side_effects: str | None
    example: str | None


class _ToolMeta(TypedDict, total=False):
    """Optional operating notes from the loaded plugin."""

    summary: str
    reset_behavior: str | None
    address_unit: str | None
    registers: list[RegisterMeta]


class PluginToolMetadata(PluginToolInfo, _ToolMeta):
    """Catalog entry with both semantic properties and their wire encodings."""

    properties: dict[str, BooleanProperty | IntegerProperty | ChoiceProperty]
    property_schema: dict[str, EnumWireProperty | IntegerWireProperty]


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
        elif kind == "integer" and type(value) is int and "x-minimum" in schema:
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

    abi: int
    id: str
    version: str
    name: str
    tools: list[PluginToolMetadata]


class _ComponentFields(_AnnotationFields, total=False):
    """Kind-specific fields. Consult property_schema for writable keys and constraints."""

    appearance: SplitAppearance
    bit_order: BitOrder | LedBarOrder
    lsb: int
    op: ReductionOp
    ticks: int
    digits: HexDigits
    show_dp: bool
    mode: BreakpointMode
    enabled: bool
    message: str
    dx: int
    dy: int
    elbow: CalloutElbow
    arrow: CalloutArrow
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
    fill_alpha: int
    font: FontFields
    gate_bottom_right: bool
    group_bits: int
    halign: str
    height: int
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
    width: int
    xor_odd: bool
    constant: int
    circuit_id: int
    circuit_name: str
    interface_ports: list[InterfacePort]
    plugin: PluginInfo
    source: PluginSourceInfo | None
    tool: PluginToolInfo
    plugin_error: ErrorInfo


class _SummaryFields(TypedDict, total=False):
    """Identity fields available for particular component kinds."""

    label: str
    circuit_id: int
    plugin: SummaryPlugin


class SummaryComponentSnapshot(_SummaryFields):
    """Compact placement and identity without ports or editable properties."""

    id: int
    agent_id: str
    kind: BuiltinKind | str
    position: list[int]
    bounds: list[list[int]]
    facing: Facing
    bits: int


class TopologyComponentSnapshot(SummaryComponentSnapshot):
    """Placement, estimated visual bounds and exact terminals for wiring."""

    visual_bounds: list[list[int]]
    ports: list[PortSnapshot]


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
    property_schema: dict[str, PropertySchema | EnumWireProperty | IntegerWireProperty]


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
    font: FontFields
    color: list[int]


class AppearancePortSnapshot(InterfacePort):
    """Ordered Pin identity with displayed and editable drawing coordinates."""

    agent_id: str
    drawing: list[int]
    editable_drawing: list[int]
    requires_replacement: bool
    geometric_side: Facing


class SymbolGeometry(TypedDict):
    """Local bounds use east-facing offsets. Drawing bounds use the actual facing."""

    kind: Literal["default", "custom"]
    local_bounds: list[list[int]]
    drawing_bounds: list[list[int]]
    anchor: list[int]
    facing: Facing
    editable_anchor: list[int]
    editable_bounds: list[list[int]]
    shape_count: int


class _ArtworkProjection(TypedDict, total=False):
    """Include artwork in snapshot fields to read the ordered custom shapes."""

    artwork: list[ShapeSource]


class CircuitAppearanceSnapshot(SymbolGeometry, _ArtworkProjection):
    """Structural symbol and Pin bindings in interface order."""

    ports: list[AppearancePortSnapshot]


LibraryKind: TypeAlias = Literal["circuit", "plugin"]
LibraryTier: TypeAlias = Literal["project", "global", "bundled", "fallback", "legacy_directory"]
CircuitVisibility: TypeAlias = Literal["public", "private"]
BundleDependencyMode: TypeAlias = Literal["local", "global"]


class CircuitLibrarySource(TypedDict):
    """Saved source hints and the digest of the last imported revision."""

    id: str
    name: str
    path: str
    fallback: str
    content_sha256: str


class CircuitOrigin(TypedDict):
    """Upstream identities for a read-only circuit and its local numeric Pin IDs."""

    library_id: str
    source_circuit_agent_id: str
    interface_hash: str
    pin_map: dict[str, str]
    transitive: bool


class _LibraryProjection(TypedDict, total=False):
    """Present for native v2 projects or when the libraries field is requested."""

    visibility: CircuitVisibility
    library_origin: CircuitOrigin | None


class CircuitExport(TypedDict):
    """Public definition available for selection by name or persistent identity."""

    agent_id: str
    name: str
    pin_count: int
    interface_fingerprint: str
    custom_appearance: bool


class _LibraryFile(TypedDict):
    """A library file in a search tier."""

    path: str
    tier: LibraryTier


class CircuitLibraryEntry(_LibraryFile):
    """Public circuit exports and the project's external dependencies."""

    kind: Literal["circuit"]
    id: str
    name: str
    content_sha256: str
    circuits: list[CircuitExport]
    plugin_sources: list[PluginSourceInfo]


class PluginLibraryEntry(_LibraryFile):
    """Validated ABI 5 identity and tool IDs."""

    kind: Literal["plugin"]
    id: str
    name: str
    version: str
    sha256: str
    tools: list[str]


class LibraryDiscoveryError(_LibraryFile):
    """A file skipped during discovery."""

    error: str


class LibraryCatalog(TypedDict):
    """Discovered libraries in search order, including diagnostics for invalid files."""

    libraries: list[CircuitLibraryEntry | PluginLibraryEntry]
    errors: list[LibraryDiscoveryError]


class ImportedCircuit(TypedDict):
    """Local identity and upstream binding of a copied definition."""

    id: int
    agent_id: str
    name: str
    source_circuit_agent_id: str
    transitive: bool
    interface_fingerprint: str


class LibraryPin(TypedDict):
    """Pin signature and instance-relative contact point."""

    source_pin_agent_id: str
    label: str
    bits: int
    output: bool
    offset: list[int]


class LibraryPinChange(TypedDict):
    """The same upstream Pin before and after a proposed update."""

    old: LibraryPin
    new: LibraryPin


class LibraryParentContact(TypedDict):
    """Effect of a Pin change at one parent instance."""

    parent_circuit: int
    instance: int
    source_pin_agent_id: str
    label: str
    old_world: list[int] | None
    new_world: list[int] | None
    disconnects: bool
    width_mismatch: bool


class CircuitUpdate(TypedDict):
    """Interface and contact changes for one imported definition."""

    circuit: int
    source_circuit_agent_id: str
    removed_upstream: bool
    retained_as_local: bool
    added_pins: list[LibraryPin]
    removed_pins: list[LibraryPin]
    changed_pins: list[LibraryPinChange]
    parent_contacts: list[LibraryParentContact]
    interface_compatible: bool


class LibraryUpdatePreview(TypedDict):
    """Proposed changes compared with the saved snapshot."""

    status: Literal["synced", "update_available"]
    circuits: list[CircuitUpdate]
    interface_compatible: bool


class _LibraryResolution(TypedDict, total=False):
    """Location on success or a reason when validation failed."""

    path: str
    tier: LibraryTier
    error: str


class _CircuitPreview(_LibraryResolution, total=False):
    """Available when the upstream project resolves and validates."""

    sha256: str
    preview: LibraryUpdatePreview


class CircuitLibraryStatus(_CircuitPreview):
    """Resolution of a locked circuit source."""

    kind: Literal["circuit"]
    id: str
    name: str
    content_sha256: str
    status: Literal["synced", "update_available", "source_offline", "mismatch"]


class PluginLibraryStatus(_LibraryResolution):
    """Resolution against the required ABI, identity and saved tools."""

    kind: Literal["plugin"]
    id: str
    version: str
    status: Literal["synced", "missing", "mismatch"]


class LibraryUpdates(TypedDict):
    """Resolution results for the requested session revision."""

    session_id: str
    revision: int
    libraries: list[CircuitLibraryStatus | PluginLibraryStatus]


class _BundleMember(TypedDict):
    """Portable filename, digest and byte count."""

    filename: str
    sha256: str
    bytes: int


class BundledWasmSummary(_BundleMember):
    """Validated external module."""

    plugin: str
    version: str


class BundledLibrarySummary(_BundleMember):
    """Optional hash-locked circuit source."""

    id: str
    name: str


class BundleCircuits(TypedDict):
    """Number of embedded definitions and the main circuit name."""

    count: int
    main: str


class BundleSummary(TypedDict):
    """Validated native project and dependency manifest."""

    project_name: str
    project_version: int
    project_bytes: int
    project_sha256: str
    circuits: BundleCircuits
    wasm_modules: list[BundledWasmSummary]
    circuit_libraries: list[BundledLibrarySummary]


class BundleExportResult(TypedDict):
    """Published bundle and the summary of its contents."""

    path: str
    sha256: str
    bytes: int
    summary: BundleSummary


class ImportedFile(TypedDict):
    """Publication outcome for one dependency."""

    path: str
    sha256: str
    status: Literal["written", "reused", "overwritten"]


class BundleImportResult(TypedDict):
    """Published project digest after rebasing dependency paths."""

    project_path: str
    project_sha256: str
    mode: BundleDependencyMode
    wasm_modules: list[ImportedFile]
    circuit_libraries: list[ImportedFile]


class _CircuitSnapshot(_LibraryProjection):
    """Definition, label and interface geometry available before instantiation."""

    id: int
    agent_id: str
    name: str
    main: bool
    label: CircuitLabelSnapshot
    custom_appearance: bool
    appearance: CircuitAppearanceSnapshot
    wires: list[WireSnapshot]
    interface_bounds: list[list[int]]
    interface_size: list[int]
    interface_ports: list[InterfacePort]


class _SnapshotCounts(TypedDict, total=False):
    """Counts before and after filtering, independent of the field selection."""

    total_components: int
    matched_components: int
    total_wires: int
    matched_wires: int


class CircuitSnapshot(_CircuitSnapshot, _SnapshotCounts):
    """Full component records, with counts when a filter is active."""

    components: list[ComponentSnapshot]


class TopologyCircuitSnapshot(_CircuitSnapshot, _SnapshotCounts):
    """Sheet topology with counts when a filter is active."""

    components: list[TopologyComponentSnapshot]


class SummaryCircuitSnapshot(_CircuitSnapshot):
    """Compact component records with counts for the entire sheet and the selection."""

    components: list[SummaryComponentSnapshot]
    total_components: int
    matched_components: int
    total_wires: int
    matched_wires: int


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
    fault: RuntimeFault | None
    report: ExecutionReport
    limited: bool
    pending_count: int


class _Seed(TypedDict, total=False):
    """Reproducible ID seed when supplied at creation."""

    id_seed: str
    seed_direction_case: SeedDirectionCase


Inspection: TypeAlias = Literal["diff", "check", "netlist", "metrics", "final"]


class _DependencyError(TypedDict, total=False):
    """Resolution failure for a missing or incompatible module."""

    error: str


class PluginDependency(_DependencyError):
    """One external module and the distinct tool IDs used across all sheets."""

    id: str
    version: str
    path: str | None
    status: Literal["loaded", "missing"]
    tools: list[str]


class _Inventory(TypedDict, total=False):
    """Present when dependencies are explicitly requested."""

    dependencies: list[PluginDependency]
    circuit_libraries: list[CircuitLibrarySource]


class _ProjectSnapshot(_Session, _Seed, _Inventory):
    """All definitions and sources in memory. Check partial and warnings before editing."""

    schema: int
    main: int
    partial: bool
    warnings: list[str]
    plugin_sources: list[PluginSourceInfo]


class ProjectSnapshot(_ProjectSnapshot):
    """Selected definitions with full component details."""

    circuits: list[CircuitSnapshot]


class TopologyProjectSnapshot(_ProjectSnapshot):
    """Selected definitions with terminal geometry and no property maps."""

    circuits: list[TopologyCircuitSnapshot]


class SummaryProjectSnapshot(_ProjectSnapshot):
    """Selected definitions with compact component details."""

    circuits: list[SummaryCircuitSnapshot]


CheckScope: TypeAlias = Literal["definition", "hierarchy"]
CheckDetail: TypeAlias = Literal["ports", "cycles", "all"]
ReleaseCapability: TypeAlias = Literal["never", "possible", "unknown"]


class PhysicalPull(TypedDict):
    """A resistor on a net without a reliable bit mapping."""

    component_id: int
    port_index: int
    value: Literal["zero", "one", "error"]


class _ControlTie(TypedDict, total=False):
    """Known single constant drive on the control net."""

    tied_constant: Literal[0, 1]


class ReleaseControl(_ControlTie):
    """One output control and its binary enabled level."""

    component_id: int
    control_port: int
    control_port_name: str
    active_level: Literal[0, 1]
    constant_enabled: bool


ReleaseClassification: TypeAlias = Literal["tied_active", "variable_or_unknown"]


class ReleaseSource(TypedDict):
    """A source port, identified once across bits and instances."""

    circuit_id: int
    circuit_name: str
    component_id: int
    kind: str
    port: int
    constant_enabled: bool


class RootSource(ReleaseSource):
    """Originating driver before any interface transfers."""

    release_capability: Literal["possible", "unknown"]


class TriStateNet(TypedDict):
    """Example net in an affected circuit definition."""

    circuit_id: int
    net_id: int


class TriStateGroup(TypedDict):
    """Warnings attributed to a single release source and classification."""

    classification: ReleaseClassification
    release_capability: Literal["possible", "unknown"]
    root_source: ReleaseSource | None
    warning_count: int
    affected_circuits: list[int]
    sample_nets: list[TriStateNet]


class TriStateSummary(TypedDict):
    """Counts across all unpulled tri-state warnings, including tied controls."""

    total_warnings: int
    tied_active_warnings: int
    variable_or_unknown_warnings: int
    groups: list[TriStateGroup]


class _Location(TypedDict, total=False):
    """Optional net, port and affected bits or conflicting widths."""

    net_id: int
    port: int
    bit_indices: list[int]
    widths: list[int]
    skipped_checks: list[str]
    pulls: list[PhysicalPull]
    root_circuit_id: int
    circuit_ids: list[int]
    cross_sheet: bool
    instance_paths: list[list[int]]
    instance_path: list[int]
    field: str
    actual: int
    limit: int
    endpoints: list[CheckEndpoint]
    aliases: list[BitWitness]
    release_controls: list[ReleaseControl]
    release_classification: ReleaseClassification
    propagated: bool
    root_sources: list[RootSource]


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
    """One output drive and its structural ability to release a bit."""

    component_id: int
    port_index: int
    source_bit: int
    release_capability: ReleaseCapability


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


class CycleMember(TypedDict):
    """Component identity qualified by its definition and instance path."""

    instance_path: list[int]
    circuit_id: int
    component: int


class CycleEndpoint(CycleMember):
    """One bit of a local terminal and its physical net."""

    port: int
    bit: int
    net_id: int


CycleHop = TypedDict(
    "CycleHop",
    {
        "kind": Literal["net", "component", "interface"],
        "from": CycleEndpoint,
        "to": CycleEndpoint,
    },
)


class CycleWitness(TypedDict):
    """One conservative feedback group and an ordered closed walk."""

    root_circuit_id: int
    circuit_id: int
    circuit_ids: list[int]
    components: list[int]
    members: list[CycleMember]
    instance_paths: list[list[int]]
    cross_sheet: bool
    structural: Literal[True]
    path: list[CycleHop]


class AnalysisBoundary(CycleMember):
    """An intentional stop in dependency discovery."""

    kind: Literal["external_input", "state", "interaction", "subcircuit", "plugin"]
    port: int | None
    net_id: int | None


class _GapDetails(TypedDict, total=False):
    """Cause-specific fields for excluded nets and traversal failures."""

    widths: list[int]
    skipped_checks: list[str]
    field: str


class CoverageGap(_GapDetails):
    """A net, component or traversal excluded from feedback analysis."""

    kind: Literal[
        "width_mismatch", "unsupported_component", "invalid_project", "hierarchy_limit"
    ]
    circuit_id: int
    instance_path: list[int]
    component: int | None
    port: int | None
    net_id: int | None


class _CycleEvidence(TypedDict, total=False):
    """Structural witnesses and exclusions returned for cycles and all."""

    analysis: Literal[
        "conservative_local_dependencies", "conservative_hierarchy_dependencies"
    ]
    cycles: list[CycleWitness]
    boundaries: list[AnalysisBoundary]
    coverage_gaps: list[CoverageGap]


class CheckResult(_CycleEvidence):
    """Successful inspection can still report circuit errors. Check result["ok"]."""

    scope: CheckScope
    ok: bool
    summary: CheckSummary
    tri_state_summary: TriStateSummary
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


class NetlistScope(TypedDict):
    """Identity and bit numbering for one circuit definition."""

    circuit_id: int
    ids: Literal["definition_local"]
    bit_order: Literal["lsb_first"]


class NetBit(TypedDict):
    """Zero-based bit within one physical net."""

    net_id: int
    bit: int


class BitAlias(TypedDict):
    """Physical net bits sharing one logical bit."""

    bit_id: int
    members: list[NetBit]


class _CircuitNetlistDetails(TypedDict, total=False):
    """Physical membership scope and per-bit alias groups."""

    scope: NetlistScope
    aliases: list[BitAlias]
    total_nets: int
    matched_nets: int


class CircuitNetlist(_Definition, _CircuitNetlistDetails):
    """Logical connectivity, external Pins, clocks and instantiated children."""

    interface: list[NetPin]
    clocks: list[ClockInfo]
    subcircuits: list[ChildInfo]
    nets: list[NetInfo]


class NetlistResult(TypedDict):
    """One entry per selected definition, without expanding child instances."""

    circuits: list[CircuitNetlist]


class _QualityCounts(TypedDict, total=False):
    """Physical turn and departure counts with quality enabled."""

    bends: int
    backtracks: int
    forward_backtracks: int
    non_normal_departures: int


class _NetQuality(_QualityCounts, total=False):
    """Ratios for reachable two-terminal peers and whole-net extent."""

    endpoint_span: int | None
    detour_ratio: float | None
    detour_ineligible_reason: Literal[
        "fanout", "unwired", "coincident_endpoints", "tunnel_island"
    ] | None
    length_over_span: float | None


class QualitySample(TypedDict):
    """A bounded sequence of wire IDs and world points explaining a finding."""

    net_id: int
    component_id: int | None
    port_index: int | None
    kind: Literal["bend", "backtrack", "non_normal_departure"]
    relation: Literal["right_angle", "peer_ahead", "behind_plane", "tangential", "backward"]
    wire_ids: list[int]
    points: list[list[int]]


class _QualitySummary(_QualityCounts, total=False):
    """Complete routing measurements before pagination."""

    eligible_pairs: int
    high_detour_pairs: int
    max_detour_ratio: float | None
    max_length_over_span: float | None


class NetMetric(_NetQuality):
    """Physical net costs in world units. Fanout excludes tunnels."""

    id: int
    label: str | None
    bits: int | None
    fanout: int
    span: int
    wire_length: int
    crossings: int


class LongestNetMetric(NetMetric):
    """One ranked net with indices into the full sheet crossing list."""

    crossing_indices: list[int]


def net_id(entry: NetInfo | LongestNetMetric) -> int:
    """Read the definition-local net ID from a netlist or ranked metrics entry."""
    return entry["net_id"] if "net_id" in entry else entry["id"]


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


class BoundaryHuggingWire(_WireEnds):
    """A segment following a component outline, including its own port face."""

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


class CrossingLeg(TypedDict):
    """One segment at a crossing and its definition-local physical net."""

    net_id: int
    wire_id: int


class CrossingPoint(TypedDict):
    """Both segment IDs and their legs in increasing wire ID order."""

    point: list[int]
    wires: list[int]
    wire_ids: list[int]
    legs: list[CrossingLeg]


class _StaticLabel(TypedDict, total=False):
    """World-space scene metadata and the exact Splitter branch when applicable."""

    branch_index: int
    port_index: int
    anchor: list[float]
    ink_bounds: list[list[float]]
    badge_bounds: list[list[float]]


class LabelItem(_StaticLabel):
    """One document label and its enclosing integer world bounds."""

    id: int
    kind: str
    object_kind: LabelKind
    label: str
    bounds: list[list[int]]


class _LabelEvidence(TypedDict):
    """The coordinate system and measurement method for label diagnostics."""

    source: LabelSource
    space: Literal["world"]


class _MeasuredFonts(TypedDict, total=False):
    """Only measured labels report the rendering scale and actual font families."""

    scale: float
    resolved_fonts: list[str]


class _StaticCoverage(TypedDict, total=False):
    """Kinds whose geometry cannot be represented in the requested mode."""

    text_scope: TextScope
    incomplete_kinds: list[str]


class LabelReport(_LabelEvidence, _MeasuredFonts, _StaticCoverage):
    """Document labels measured or estimated without runtime values."""

    host_font_dependent: bool
    included: list[LabelKind]
    excluded: list[str]
    items: list[LabelItem]


class LabelOverlap(_LabelEvidence):
    """Positive-area intersection of two label boxes."""

    a: LabelItem
    b: LabelItem
    bounds: list[list[int]]


class WireLabelCollision(_LabelEvidence, _WireEnds):
    """Portion of a wire inside the owner's label box."""

    owner: LabelItem
    relation: Literal["self_width_caption", "self_branch_caption", "self_label", "unrelated"]
    wire_id: int
    net_id: int


class _LayoutDiagnosticsDetails(TypedDict, total=False):
    """Present when the query includes a label mode."""

    label_overlaps: list[LabelOverlap]
    wire_label_collisions: list[WireLabelCollision]
    self_branch_caption_collisions: int
    self_width_caption_collisions: int
    unrelated_wire_label_collisions: int
    labels: LabelReport


class LayoutDiagnostics(_LayoutDiagnosticsDetails):
    """Sorted layout findings in world coordinates for one definition."""

    overlapping_components: list[ComponentOverlap]
    wire_body_collisions: list[WireBodyCollision]
    boundary_hugging_wires: list[BoundaryHuggingWire]
    dangling_wire_ends: list[DanglingWireEnd]
    unconnected_ports: list[UnconnectedPort]
    crossing_points: list[CrossingPoint]


class _CircuitMetricsDetails(_QualitySummary, total=False):
    """Continuation token omitted on the last page."""

    quality_samples: list[QualitySample]
    next_cursor: str


class CircuitMetrics(_Definition, _Geometry, _CircuitMetricsDetails):
    """Geometry and longest nets of one sheet. Empty sheets have no bounds."""

    multi_endpoint_nets: int
    max_net_span: int
    bounds: list[list[int]] | None
    nets: list[LongestNetMetric]
    nets_total: int
    top_longest_nets: list[LongestNetMetric]
    layout: LayoutDiagnostics


class _LabelTotals(TypedDict, total=False):
    """Intersection counts across the selected sheets when labels are enabled."""

    wire_label_collisions: int
    label_overlaps: int


class MetricsTotals(_Geometry, _QualitySummary, _LabelTotals):
    """Counts summed once per selected definition, regardless of instance count."""

    circuits: int
    overlapping_components: int
    wire_body_collisions: int
    boundary_hugging_wires: int
    dangling_wire_ends: int
    unconnected_ports: int


class _MetricsOptions(TypedDict, total=False):
    """Label analysis and per-sheet pagination when selected."""

    labels: MetricsLabels
    quality: bool
    text_scope: TextScope
    net_limit: int
    net_cursor: str


class MetricsOptions(_MetricsOptions, total=False):
    """Select a candidate circuit and control its metrics in a plan, patch or edit.

    The quality boolean requests geometry statistics. Use RoutingPolicy.quality
    to select a routing objective.
    """

    circuit: Selector
    nets: NetSelection
    sort: NetSort


class MetricsQuery(_MetricsOptions):
    """Effective selection and ranking, including protocol defaults."""

    nets: NetSelection
    sort: NetSort


class MetricsResult(TypedDict):
    """Compare totals and per-sheet wiring costs across placement or routing policies."""

    query: MetricsQuery
    circuits: list[CircuitMetrics]
    totals: MetricsTotals


class RouteSummary(TypedDict):
    """Batch additions before normalization and new open ends after normalization."""

    routed_wire: int
    routed_tunnel: int
    already_connected: int
    total_wires_added: int
    total_tunnels_added: int
    total_crossings: int
    dangling_ends_added: int


class HardLimits(TypedDict, total=False):
    """Absolute caps on the final normalized physical net."""

    max_crossings: int
    max_wire_length: int
    max_wire_span: int
    max_fanout_direct: int


class RouteAttempt(TypedDict, total=False):
    """A sampled elbow, search window, rejected tap, stub or placement."""

    kind: str
    pass_index: int
    reversed: bool
    bounds: list[list[int]]
    position: list[int]
    pops_used: int
    rejected: str | None


class AttemptEvidence(TypedDict, total=False):
    """Bounded samples with aggregate counters."""

    candidate_count: int
    blocker_count: int
    blockers: list[RouteBlocker]
    contact_count: int
    attempts: list[RouteAttempt]
    windows: list[RouteAttempt]
    pops_used: int
    rejected_alternatives: list[RouteAttempt]
    contact_proof: list[list[int]]
    truncated: bool


class RouteScore(TypedDict):
    """History-free integer costs, including each term and their sum."""

    length: int
    turns: int
    crossings: int
    detour: int
    forward_backtracks: int
    boundary_hug: int
    soft_text: int
    total: int


class RouteLabelHit(_WireEnds):
    """One clipped text intersection, including zero-cost terminal escapes."""

    owner: int | None
    branch: int | None
    port_index: int | None
    kind: str
    source: LabelSource
    relation: Literal["self_width_caption", "self_branch_caption", "self_label", "unrelated"]
    soft: bool
    bounds: list[list[int]]
    distance: int
    penalty: int


class _RouteScores(TypedDict, total=False):
    """Extra evidence supplied by tidy routing or soft text avoidance."""

    score: RouteScore
    losing_score: RouteScore | None
    retries: int
    failed_constraints: list[str]
    label_hits: list[RouteLabelHit]


class RouteExplanation(AttemptEvidence, _RouteScores):
    """Selected search decisions and final net measurements."""

    request_index: int
    trial_index: int
    pass_index: int
    tap_search: TapSearch
    allow_reverse: bool
    name_mode: Literal["automatic", "exact"]
    tunnel_label: str | None
    root: Endpoint
    taps: list[TapRequest]
    guide: Guide | None
    policy: RoutingOptions
    order: Literal["request", "optimized"]
    endpoint_order: list[list[int]]
    junctions: list[list[int]]
    spine: list[list[list[int]]]
    costs: RoutingCosts
    reversed: bool
    tunnel_trigger: str | None
    mode: str
    measured: NetMetric | None
    wire_ids: list[int]
    hard_limits: HardLimits | None


class _Evidence(TypedDict, total=False):
    """Present when explanation or final validation is requested."""

    wire_ids: list[int]
    explanation: RouteExplanation


class _Lane(TypedDict, total=False):
    """Zero-based bundle and lane, with the actual X or Y of the trunk."""

    bundle_index: int
    lane_index: int
    lane_coordinate: int


class _RouteEnds(TypedDict):
    """Open ends introduced by this operation on the normalized sheet."""

    new_dangling_ends: list[DanglingWireEnd]
    dangling_ends_added: int


class _Recovery(TypedDict, total=False):
    """Present for a net recovered by a bounded routing retry."""

    recovered: Literal[True]
    recovery_strategy: Literal["promote_blocked_net", "balanced_crossing_cost"]


class RouteOutcome(_Evidence, _Lane, _RouteEnds, _Recovery):
    """Result for one requested net, in request order."""

    name: str | None
    mode: Literal["wire", "tunnel", "already_connected"]
    trial_index: int
    pass_index: int
    tunnel_trigger: str | None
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


class _GroupIndex(TypedDict, total=False):
    """Present for partition banks."""

    group_index: int


class BoundaryOutcome(RouteOutcome, _GroupIndex):
    """A bank request after substitution of all child interfaces."""

    boundary_index: int
    side: Literal["inside", "outside"]
    endpoints: list[Endpoint]


class BankResult(TypedDict):
    """Routing results in boundary request order for one side of a cut."""

    nets: list[BoundaryOutcome]
    summary: RouteSummary


class BoundaryRouting(TypedDict):
    """Generated child and parent routes for an extracted subcircuit."""

    inside: BankResult
    outside: BankResult


class CutImpact(TypedDict):
    """Path relative to each occurrence of the source sheet."""

    source_id: int
    kind: str
    instance_path: list[int]
    ui_impact: Literal[
        "control_in_child", "display_in_child", "annotation_in_child",
        "tunnel_scope_changed", "plugin_ui_in_child",
    ]
    plugin: dict[str, str] | None


class _CutPackage(TypedDict, total=False):
    """Custom package inputs and the Pins whose slots were automatic."""

    recipe: SymbolRecipe
    generated_pins: list[int]
    require_all_pins: bool


class ExtractedGroup(_CutPackage):
    """Child definition, generated interface size and replacement instance."""

    routing: BoundaryRouting
    new_circuit_id: int
    circuit: int
    candidate_ids: list[int]
    group_index: int
    wires: list[WireSnapshot]
    tunnels: list[RoutedTunnel]
    boundaries: list[PlannedBoundary]
    impacts: list[CutImpact]
    ports: list[list[int]]
    bounds: list[list[int]]
    budget: CutBudget
    child_after: _Counts
    inferred_fields: list[list[str]]
    instance_agent_id: str
    new_circuit_agent_id: str
    circuit_id: int
    name: str
    component_count: int
    port_count: int
    generated_components: int
    boundary_pins: list[BoundaryPin]
    symbol: SymbolGeometry
    slots: list[AppearancePortSnapshot]
    moved_components: list[MovedComponent]
    instance_id: int
    position: list[int]


class ById(TypedDict):
    """Fields for by id."""

    id: int


class ByIdEndpoint(ById):
    """Fields for by id endpoint."""

    port: Selector


class ByAlias(TypedDict):
    """Fields for by alias."""

    alias: str


class ByAliasEndpoint(ByAlias):
    """Fields for by alias endpoint."""

    port: Selector


class ByAgentId(TypedDict):
    """Fields for by agent id."""

    agent_id: str


class ByAgentIdEndpoint(ByAgentId):
    """Fields for by agent id endpoint."""

    port: Selector


class ByLabel(TypedDict):
    """Fields for by label."""

    label: str


class ByLabelEndpoint(ByLabel):
    """Fields for by label endpoint."""

    port: Selector


Reference: TypeAlias = ById | ByAgentId


class _NeighborhoodOptions(TypedDict, total=False):
    """Defaults to one hop with named tunnels joined."""

    hops: int
    include_tunnels: bool


class NeighborhoodQuery(_NeighborhoodOptions):
    """Follow nets from one or more components on a single sheet."""

    targets: Sequence[Reference]


Target: TypeAlias = ById | ByAlias | ByAgentId

ItemSelector: TypeAlias = Target | ByLabel

Endpoint: TypeAlias = (
    ByIdEndpoint | ByAliasEndpoint | ByAgentIdEndpoint | ByLabelEndpoint
)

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
    inside_guide: Guide
    outside_guide: Guide


class BoundarySelection(_BoundaryFields):
    """Echoed selector on the original cut net."""

    endpoint: Endpoint


class _ExtractionFields(TypedDict, total=False):
    """Optional replacement instance binding, cut choices and symbol layout."""

    instance_alias: str


class _GroupFields(_ExtractionFields, total=False):
    """Optional definition alias and requested position before placement."""

    alias: str
    position: list[int]
    boundaries: list[BoundarySelection]


class GroupSelection(_GroupFields):
    """Explicit selection supplied to the partitioner before IDs are remapped."""

    appearance: CutAppearance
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
    alignment: list[Alignment] | dict[str, list[Alignment]]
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
    alignment: list[Alignment] | dict[str, list[Alignment]]
    owner_agent_id: str
    circuit_id: int
    circuit_agent_id: str
    circuit_target_alias: str


class BindingChange(TypedDict):
    """Custom drawing coordinates before and after a binding edit."""

    pin: int
    before: list[int] | None
    after: list[int] | None


class _PinEffects(TypedDict, total=False):
    """Reconciled bindings and changed contacts when the component is a Pin."""

    binding_changes: list[BindingChange]
    parent_contacts: list[ParentContactDelta]


class AddComponentChange(_Placement, _PlacementOptions, _PinEffects, _AnnotationFields):
    """Placed built-in or subcircuit instance."""

    op: Literal["add_component"]
    kind: str
    properties: DocumentProperties


class _PluginFields(TypedDict, total=False):
    """Plugin document fields and dependency identity if supplied."""

    plugin: str
    version: str
    source: PluginSourceInfo
    label: str
    color: list[int]
    font: FontFields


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


class UpdateComponentChange(_OwnedChange, _PinEffects):
    """Updated component properties."""

    op: Literal["update_component"]
    id: int
    properties: DocumentProperties
    facing: Facing


class MoveChange(_OwnedChange, _PinEffects):
    """Requested destination of the moved component."""

    op: Literal["move_component"]
    id: int
    position: list[int]


class RemoveChange(_OwnedChange, _PinEffects):
    """Removed local item."""

    op: Literal["remove_wire", "remove_component"]
    id: int


class AddWireChange(_WireEnds, _PlacementOptions):
    """Normalized surviving wire segments."""

    op: Literal["add_wire", "add_raw_wire"]
    collision_checks: bool
    circuit: int
    id: int
    agent_id: str
    wire_ids: list[int]
    wire_agent_ids: list[str]


class InsertedSegment(_WireEnds):
    """Identity and coordinates at insertion before normalization."""

    circuit: int
    id: int
    agent_id: str


class AddPolylineChange(_PlacementOptions):
    """One atomic operation with insertion and survivor identities."""

    op: Literal["add_polyline", "add_raw_polyline"]
    circuit: int
    segments: list[InsertedSegment]
    wire_ids: list[int]
    wire_agent_ids: list[str]
    collision_checks: bool


class SymbolRecipe(TypedDict):
    """Resolved generator inputs for replay with the same local Pin IDs."""

    width: int
    height: int
    title: str
    fill: list[int]
    stroke: list[int]
    pin_labels: bool
    ports: list[SideBinding]
    require_all_pins: bool


class _AppearanceResult(_OwnedChange):
    """Resulting geometry, complete slots and effects at execution time."""

    symbol: SymbolGeometry
    slots: list[AppearancePortSnapshot]
    binding_changes: list[BindingChange]
    parent_contacts: list[ParentContactDelta]
    bounds: list[list[int]]
    interface_ports: list[InterfacePort]
    materialized_default: bool


class _PackageOptions(TypedDict, total=False):
    """Generator inputs echoed when supplied."""

    title: str
    width: int
    height: int
    fill: list[int]
    stroke: list[int]
    pin_labels: bool
    ports: list[PortPlacement]


class SetAppearanceChange(_AppearanceResult, _PackageOptions):
    """Creation recipe and all automatically assigned Pin IDs."""

    op: Literal["set_appearance"]
    recipe: SymbolRecipe
    generated_pins: list[int]
    require_all_pins: bool
    replace_artwork: bool


class _DefaultSource(TypedDict, total=False):
    """Original drawing and editable coordinates when fixing default styling."""

    default_appearance: CircuitAppearanceSnapshot


class UpdateAppearanceChange(_AppearanceResult, _DefaultSource):
    """Exact binding edits that retain existing artwork."""

    op: Literal["update_appearance"]
    materialize_default: bool
    bindings: list[PortPlacement]


class ResetAppearanceChange(_AppearanceResult):
    """Restored default interface."""

    op: Literal["reset_appearance"]


AppearanceChange: TypeAlias = (
    SetAppearanceChange | UpdateAppearanceChange | ResetAppearanceChange
)


class _Avoidance(TypedDict, total=False):
    """World rectangles and optional document label geometry."""

    keepouts: Sequence[KeepoutRect]
    avoid_labels: LabelAvoidance


class _RouteAvoidance(_Avoidance, total=False):
    """Routing quality is independent of the metrics quality boolean."""

    label_policy: LabelPolicy
    quality: RouteQuality
    forbid_unrelated_label_hits: bool


class _Alignment(TypedDict, total=False):
    """Match anchors by default or a specified placement edge."""

    edge: AlignEdge


class AlignConstraint(_Alignment):
    """Place selected components at a common X or Y."""

    axis: Literal["x", "y"]
    members: Sequence[Target]


class SheetAlignment(_Alignment):
    """Align local handles from one circuit builder."""

    axis: Literal["x", "y"]
    members: Sequence[ComponentRef]


class _Distribution(TypedDict, total=False):
    """Choose an exact anchor pitch or a minimum clear gap."""

    mode: DistributeMode


class DistributeConstraint(_Distribution):
    """Space ordered component selectors along one axis."""

    axis: Literal["x", "y"]
    spacing: int
    members: Sequence[Target]


class SheetDistribution(_Distribution):
    """Distribute local handles from one circuit builder."""

    axis: Literal["x", "y"]
    spacing: int
    members: Sequence[ComponentRef]


class PartialColumn(TypedDict):
    """An ordered prefix of component selectors at one logical level."""

    index: int
    members: Sequence[Target]


class LayoutColumn(TypedDict):
    """CircuitBuilder version of PartialColumn using local component handles."""

    index: int
    members: Sequence[ComponentRef]


class _FanoutOptions(TypedDict, total=False):
    """Perpendicular offsets are tried in request order, in world units."""

    distance: int
    offsets: Sequence[int]
    rotate: bool


class SingleFanout(_FanoutOptions):
    """Single-consumer Constant, Power and Ground placement policy."""

    mode: FanoutMode


class EffectiveFanout(TypedDict):
    """Resolved source policy including defaults."""

    mode: FanoutMode
    distance: int
    offsets: list[int]
    rotate: bool


class LayoutSearch(TypedDict):
    """Performed obstacle probes and limits of the placement pass."""

    probes: int
    probe_limit: int
    coordinate_limit: int
    max_level: int
    max_offsets: int


class LayoutTieBreak(TypedDict):
    """Deterministic ordering of graph sweeps and source trials."""

    sweeps: int
    order: list[str]
    nearby_order: str


class LayoutContact(TypedDict):
    """Terminal pairs [component, port] at a fixed point before and after layout."""

    position: list[int]
    wires: list[int]
    before: list[list[int]]
    after: list[list[int]]


class _LayoutFields(_Avoidance, total=False):
    """Explicit constraints and fixed-wire diagnostics when applicable."""

    nets: list[list[Endpoint]]
    columns: list[list[Target]]
    partial_columns: list[PartialColumn]
    align: list[AlignConstraint]
    distribute: list[DistributeConstraint]
    wire_warning: str
    contact_changes: list[LayoutContact]


class LayoutChange(_OwnedChange, _LayoutFields):
    """Effective constraints, chosen placements and edit counts."""

    op: Literal["layout_circuit"]
    moved_components: int
    wire_action: WireAction
    connectivity: LayoutConnectivity
    pinned: list[Target]
    lock_x: list[Target]
    lock_y: list[Target]
    keep_facing: list[Target]
    origin: list[int]
    column_gap: int
    row_gap: int
    text: LayoutText
    single_fanout: EffectiveFanout
    ordered_columns: list[list[int]]
    inferred_columns: list[list[int]]
    empty_levels: list[int]
    displaced_edges: list[list[int]]
    tie_break: LayoutTieBreak
    layout_search: LayoutSearch
    placements: list[PlannedPlacement]
    cleared_wires: int


class _Wiring(_OwnedChange):
    """Surviving route geometry."""

    wires: list[WireSnapshot]
    tunnels: list[RoutedTunnel]


class _SinglePolicy(TypedDict, total=False):
    """Per-call routing choices."""

    policy: RoutingOptions


class _GuideFields(TypedDict, total=False):
    """Optional routing guide."""

    name: str
    waypoints: list[list[int] | dict[Literal["x", "y"], int]]
    trunk: list[list[int]] | dict[Literal["x", "y"], int]
    route_mode: RouteMode
    corner: RouteCorner


class _Connection(_RouteEnds, _Evidence, _Wiring, _SinglePolicy, _GuideFields, _RouteAvoidance):
    """One planned connection."""

    mode: Literal["wire", "tunnel", "already_connected"]
    style: RouteStyle


class TapSelection(TypedDict):
    """Echoed tap endpoint and literal or relative point."""

    endpoint: Endpoint
    at: PatchPoint


class _NetFields(TypedDict, total=False):
    """Optional single-net decisions from the original request."""

    root: Endpoint
    taps: list[TapSelection]
    tap_search: TapSearch
    allow_reverse: bool
    name_mode: Literal["automatic", "exact"]
    hard_limits: HardLimits
    forbid_dangling: bool
    explain: bool


class ConnectPortsChange(_Connection, _ConnectedPorts, _NetFields):
    """Resolved two-port operation."""

    op: Literal["connect_ports"]


class ConnectNetChange(_Connection, _NetFields):
    """Resolved multi-port operation."""

    op: Literal["connect_net"]
    endpoints: list[Endpoint]


class _Order(_RouteAvoidance, total=False):
    """Request indices in the chosen routing order."""

    explain: bool
    forbid_dangling: bool
    order: Literal["request", "optimized"]
    routing_order: list[int]


class _BundleFields(TypedDict, total=False):
    """Input bundles in their original order."""

    bundles: list[RouteBundle]


class RouteNetsChange(_RouteEnds, _Wiring, _Order, _BundleFields):
    """Batch route results in request order."""

    op: Literal["route_nets", "connect_nets"]
    nets: list[RouteOutcome]
    policy: RoutingOptions
    summary: RouteSummary


class AffectedNet(TypedDict):
    """Pre-edit logical net and all of its original terminal and wire IDs."""

    net_id: int
    endpoints: list[ByIdEndpoint]
    tunnels: list[ByIdEndpoint]
    wire_ids: list[int]


class RetainedAbutment(TypedDict):
    """Ports still in direct physical contact after wire removal."""

    net_id: int
    position: list[int]
    endpoints: list[ByIdEndpoint]


class _NetRemoval(TypedDict):
    """Original geometry and identities removed from the selected nets."""

    affected_nets: list[AffectedNet]
    removed_wires: list[WireSnapshot]
    removed_tunnels: list[RoutedTunnel]


class DisconnectNetChange(_OwnedChange, _NetRemoval):
    """Selective removal with explicit surviving contacts."""

    op: Literal["disconnect_net"]
    remove_tunnels: bool
    retained_abutments: list[RetainedAbutment]


class AffectedEndpoints(TypedDict):
    """Editable local routing endpoints and surviving contacts for one net."""

    net_id: int
    endpoints: list[ByIdEndpoint]
    retained_abutments: list[RetainedAbutment]


def affected_net_endpoints(change: DisconnectNetChange) -> list[AffectedEndpoints]:
    """Copy endpoint lists in selection order, including only surviving tunnels.

    Review retained_abutments before reconnecting coincident ports. Skip groups
    with fewer than two endpoints when submitting a route request.
    """
    contacts: dict[int, list[RetainedAbutment]] = {}
    for contact in change["retained_abutments"]:
        contacts.setdefault(contact["net_id"], []).append(deepcopy(contact))
    groups: list[AffectedEndpoints] = []
    for net in change["affected_nets"]:
        endpoints = deepcopy(net["endpoints"])
        if not change["remove_tunnels"]:
            endpoints.extend(deepcopy(net["tunnels"]))
        groups.append({
            "net_id": net["net_id"],
            "endpoints": endpoints,
            "retained_abutments": contacts.get(net["net_id"], []),
        })
    return groups


class ReroutePlacement(_Placement, _PlacementOptions, _Orientation):
    """A component moved in place, with its previous anchor and facing."""

    previous_position: list[int]
    previous_facing: Facing


class ReroutedNet(RouteOutcome):
    """One batch outcome linked to its pre-edit net."""

    net_id: int


class RerouteNetsChange(_RouteEnds, _Wiring, _NetRemoval, _Order, _PinEffects):
    """Atomic placements, skipped net IDs and complete routing results."""

    op: Literal["reroute_nets"]
    replace_tunnels: bool
    moved_components: list[ReroutePlacement]
    skipped_nets: list[int]
    rerouted_nets: int
    nets: list[ReroutedNet]
    policy: RoutingOptions
    summary: RouteSummary


class ExtractChange(_Wiring, _SinglePolicy, _ExtractionFields, _CutPackage):
    """Definition, placement and moved component mapping."""

    routing: BoundaryRouting
    before: _Counts
    after: _Counts
    exclusions: list[Exclusion]
    candidate_ids: list[int]
    generated_components: int
    port_count: int
    component_count: int
    op: Literal["extract_subcircuit"]
    appearance: CutAppearance
    child_after: _Counts
    inferred_fields: list[list[str]]
    boundaries: list[PlannedBoundary]
    impacts: list[CutImpact]
    budget: CutBudget
    bounds: list[list[int]]
    ports: list[list[int]]
    name: str
    position: list[int]
    new_circuit_id: int
    new_circuit_agent_id: str
    instance_id: int
    instance_agent_id: str
    moved_components: list[MovedComponent]
    boundary_pins: list[BoundaryPin]
    symbol: SymbolGeometry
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
    limits: PartitionLimits | None
    exclusions: list[Exclusion]
    before: _Counts
    after: _Counts


class SynthesisPin(TypedDict):
    """A one-bit Pin in the requested interface order."""

    name: str
    id: int
    agent_id: str
    position: list[int]


class SynthesisOutput(SynthesisPin):
    """The expression used before gate lowering."""

    expression: str


class SynthesisCounts(TypedDict):
    """Generated items, including constants in the component total."""

    components: int
    pins: int
    gates: int
    wires: int


class _SynthesisDetails(TypedDict, total=False):
    """The selected cover is present only for table synthesis."""

    style: SynthesisStyle
    form: SynthesisForm
    alias: str


class SynthesizeCircuitChange(_SynthesisDetails):
    """Created or rebuilt circuit with the exact ordered synthesis result."""

    op: Literal["synthesize_circuit"]
    circuit: int
    circuit_agent_id: str
    name: str
    replaced: bool
    mode: Literal["table", "expressions"]
    basis: SynthesisBasis
    two_input_only: bool
    inputs: list[SynthesisPin]
    outputs: list[SynthesisOutput]
    counts: SynthesisCounts
    estimated_crossings: int
    estimated_wires: int
    shared_terms: int
    shared_inverters: int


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
    cells: list[PlaCell]


class VisibilityChange(_OwnedChange):
    """Visibility applied to a local definition."""

    op: Literal["set_circuit_visibility"]
    visibility: CircuitVisibility


class LabelChange(_OwnedChange):
    """Circuit whose interface label was edited."""

    op: Literal["set_circuit_label"]


PatchChange: TypeAlias = (
    RomChange
    | PlaChange
    | VisibilityChange
    | LabelChange
    | AddComponentChange
    | AddPluginChange
    | UpdatePluginChange
    | UpdateComponentChange
    | MoveChange
    | RemoveChange
    | AddPolylineChange
    | AddWireChange
    | AppearanceChange
    | LayoutChange
    | ConnectPortsChange
    | ConnectNetChange
    | RouteNetsChange
    | DisconnectNetChange
    | RerouteNetsChange
    | ExtractChange
    | PartitionChange
    | AddCircuitChange
    | SynthesizeCircuitChange
    | RenameCircuitChange
    | DefinitionChange
)


IdentityRole: TypeAlias = Literal["create", "read", "write", "remove", "constraint"]

ObjectKind: TypeAlias = Literal["component", "wire", "circuit"]


class IdentityObject(TypedDict):
    """A generation scoped by the owner and its persistent identity."""

    kind: ObjectKind
    circuit: int
    id: int
    local_ids: list[int]
    agent_id: str
    owner_agent_id: str
    aliases: list[str]
    present: bool
    geometry_op_index: int | None


class IdentityUse(TypedDict):
    """A resolved input or an effect of an operation on a generation."""

    op_index: int
    object: int
    field_path: str
    role: IdentityRole


LineageEdge = TypedDict(
    "LineageEdge",
    {
        "step": int,
        "from": int,
        "to": int | None,
        "kind": Literal["move", "merge", "split", "remove"],
    },
)


class WireCut(TypedDict):
    """Source segment, witness and geometry writer for an interior cut."""

    step: int
    wire: int
    position: list[int]
    reason: Literal["terminal", "perpendicular_endpoint", "intentional_stop"]
    subject: int | None
    geometry_op_index: int | None


class IdentityJournal(TypedDict):
    """Object indices are valid only inside this transaction."""

    objects: list[IdentityObject]
    operations: list[IdentityUse]
    lineage: list[LineageEdge]
    cuts: list[WireCut]


class FinalPlacement(_Placement):
    """Fields for final placement."""

    kind: str


class FinalSheet(TypedDict):
    """Fields for final sheet."""

    circuit: int
    agent_id: str
    components: list[FinalPlacement]
    wires: list[WireSnapshot]


class MoveDestination(TypedDict):
    """Fields for move destination."""

    circuit: int
    id: int
    agent_id: str
    to: list[int]


class DeltaCoverage(TypedDict):
    """Check complete before interpreting an absent document delta."""

    total: int
    returned: int
    complete: bool
    max_entries: int
    max_bytes: int


class ShapePaint(TypedDict):
    """Document colors and stroke width. A missing color disables that layer."""

    stroke: list[int] | None
    fill: list[int] | None
    width: int


class ShapeCorners(TypedDict):
    """Opposite corners of the local drawing bounds."""

    a: PointDict
    b: PointDict


class RectangleSource(ShapeCorners):
    """A zero corner radius describes a square corner."""

    radius: int


class PolySource(TypedDict):
    """Polyline or closed polygon vertices in drawing order."""

    points: list[PointDict]
    closed: bool


class CurveSource(ShapeCorners):
    """Quadratic curve endpoints and control point."""

    control: PointDict


class TextSource(TypedDict):
    """Editable label with its local anchor and font."""

    at: PointDict
    text: str
    font: FontFields
    anchor: Literal["start", "middle", "end"]


class _Rectangle(TypedDict):
    """Rectangular geometry."""

    rect: RectangleSource


class _Ellipse(TypedDict):
    """Ellipse bounds."""

    ellipse: ShapeCorners


class _Polyline(TypedDict):
    """Open or closed path."""

    poly: PolySource


class _Curve(TypedDict):
    """Curved path."""

    curve: CurveSource


class _Text(TypedDict):
    """Text geometry."""

    text: TextSource


ShapeGeometry: TypeAlias = _Rectangle | _Ellipse | _Polyline | _Curve | _Text


class ShapeSource(TypedDict):
    """One shape in a symbol's drawing order."""

    id: int
    geometry: ShapeGeometry
    paint: ShapePaint


class SymbolSource(TypedDict):
    """Fields for symbol source."""

    anchor: PointDict
    facing: Facing
    ports: dict[str, PointDict]
    shapes: list[ShapeSource]


class VisibilityDelta(TypedDict):
    """Publication setting before and after a patch."""

    field: Literal["visibility"]
    circuit: int
    before: CircuitVisibility
    after: CircuitVisibility


class LabelDelta(TypedDict):
    """Fields for label delta."""

    field: Literal["label"]
    before: CircuitLabelSnapshot | None
    after: CircuitLabelSnapshot | None
    circuit: int


class BindingDelta(BindingChange):
    """One normalized, circuit-scoped custom binding change."""

    field: Literal["binding"]
    circuit: int


class ArtworkDelta(TypedDict):
    """Fields for artwork delta."""

    field: Literal["artwork"]
    before: SymbolSource | None
    after: SymbolSource | None
    circuit: int


class PluginSourcesDelta(TypedDict):
    """Fields for plugin sources delta."""

    field: Literal["plugin_sources"]
    before: list[PluginSourceInfo]
    after: list[PluginSourceInfo]


class PropertyDelta(TypedDict):
    """Fields for property delta."""

    field: Literal["property"]
    before: JsonValue
    after: JsonValue
    circuit: int
    id: int
    name: str


class RomRangeDelta(TypedDict):
    """Fields for rom range delta."""

    field: Literal["rom_range"]
    before: int
    after: int
    circuit: int
    id: int
    start: int
    end: int


class PlaCellDelta(TypedDict):
    """Fields for pla cell delta."""

    field: Literal["pla_cell"]
    before: bool | AndValue | None
    after: bool | AndValue | None
    circuit: int
    id: int
    plane: Literal["and", "or"]
    row: int
    column: int


DocumentDelta: TypeAlias = (
    LabelDelta
    | VisibilityDelta
    | BindingDelta
    | ArtworkDelta
    | PluginSourcesDelta
    | PropertyDelta
    | RomRangeDelta
    | PlaCellDelta
)


class PortContact(TypedDict):
    """Fields for port contact."""

    pin: int
    position: list[int]
    bits: int
    output: bool
    wires: list[int]
    peers: list[list[int]]


class ContactDelta(TypedDict):
    """Fields for contact delta."""

    component: int
    before: list[PortContact]
    after: list[PortContact]


class ParentContactDelta(ContactDelta):
    """Fields for parent contact delta."""

    circuit: int


class PlacementDelta(TypedDict):
    """Fields for placement delta."""

    id: int
    before: FinalPlacement | None
    after: FinalPlacement | None


class WireDelta(TypedDict):
    """Fields for wire delta."""

    id: int
    before: WireSnapshot | None
    after: WireSnapshot | None


class SheetDelta(TypedDict):
    """Fields for sheet delta."""

    circuit: int
    before: str | None
    after: str | None
    components: list[PlacementDelta]
    wires: list[WireDelta]
    component_ids: dict[str, list[int] | None]
    wire_ids: dict[str, list[int]]
    parent_contacts: list[ContactDelta]


class PatchDiff(TypedDict):
    """Fields for patch diff."""

    circuits: list[SheetDelta]
    main_before: int
    main_after: int
    fields: list[DocumentDelta]
    coverage: DeltaCoverage


class Alignment(TypedDict):
    """Fields for alignment."""

    field: str
    axis: Literal["x", "y"]
    anchor: int
    target: float
    achieved: float
    rounding_delta: float


class Exclusion(TypedDict, total=False):
    """Fields for exclusion."""

    id: int
    reason: str
    kind: str


class CutBudget(TypedDict, total=False):
    """Fields for cut budget."""

    selected_components: int
    routed_wires: None
    routed_tunnels: None
    generated_pins: int
    components: int
    external_ports: int
    internal_wires: int
    component_limit: int | None
    port_limit: int | None


class CutDriver(TypedDict, total=False):
    """Fields for driver witness."""

    id: int
    port: int
    inside: bool
    bit: int
    source_bit: int
    via_splitter: bool
    pull: bool


class RoutingCosts(TypedDict):
    """Fields for routing costs."""

    crossing: int
    turn: int
    pop_limit: int


FinalStatus: TypeAlias = Literal[
    "present",
    "removed",
    "moved",
    "merged",
    "split",
    "unknown",
    "ambiguous",
    "wrong_scope",
    "not_projected",
]


class _FinalStatus(TypedDict):
    """Resolution of a reference at the end of a successful batch."""

    status: FinalStatus


class FinalComponent(_FinalStatus, total=False):
    """Final world geometry for present parts, or the new identity of a moved part."""

    survivors: list[WireSnapshot]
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


class _CandidateInspections(TypedDict, total=False):
    """Default inspections on the disposable plan or patch candidate."""

    check: CheckResult
    metrics: MetricsResult
    diff: PatchDiff
    final: list[FinalSheet]
    moved: list[MoveDestination]
    aliases: dict[str, list[int]]
    netlist: NetlistResult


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
    inferred_column: int | None
    inferred_row: int | None
    reason: Literal[
        "pinned", "keep", "header", "explicit", "flow", "nearby", "fallback", "relative"
    ]
    bounds: list[list[int]]
    pinned: bool
    keep_facing: bool
    lock_x: bool
    lock_y: bool
    selector_paths: list[str]
    obstacle: int | None
    fallback_reason: str | None
    nearby_target: list[int] | None
    nearby_offset: int | None


class PartitionLimits(TypedDict):
    """Effective per-child budgets including generated components."""

    max_components_per_sheet: int
    max_external_ports: int


class PartitionCandidate(TypedDict):
    """One prefix of a growing cluster."""

    id: int
    score: int
    components: int
    external_ports: int
    failed_budgets: list[str]


class PartitionAttempt(TypedDict):
    """Candidates in visit order and length of the chosen prefix."""

    seed: int
    candidates: list[PartitionCandidate]
    selected: int


class PartitionInference(TypedDict):
    """Weighted sparse edges and growth attempts."""

    weights: list[dict[str, int]]
    attempts: list[PartitionAttempt]


class PlannedBoundary(TypedDict):
    """Directional cut and original endpoint witnesses."""

    net: int
    boundary_index: int
    inside_endpoints: list[Endpoint]
    outside_endpoints: list[Endpoint]
    instance_endpoint: Endpoint
    parent_link: dict[str, int]
    pin: int
    inside_guide: Guide | None
    outside_guide: Guide | None
    endpoint: Endpoint
    inside: list[Endpoint]
    outside: list[Endpoint]
    drivers: list[CutDriver]
    bits: int
    output: bool
    label: str
    pin_at: list[int]
    symbol_at: list[int]


class Proposal(_RouteAvoidance, _BundleFields, total=False):
    """Operation-specific decisions on a disposable candidate."""

    circuit: int
    op: Literal[
        "layout_circuit",
        "route_nets",
        "connect_nets",
        "connect_ports",
        "connect_net",
        "synthesize_circuit",
        "disconnect_net",
        "reroute_nets",
        "extract_subcircuit",
        "auto_partition",
        "update_appearance",
        "set_appearance",
        "reset_appearance",
    ]
    name: str
    circuit_agent_id: str
    alias: str
    replaced: bool
    mode: Literal["table", "expressions", "wire", "tunnel", "already_connected"]
    basis: SynthesisBasis
    style: SynthesisStyle
    two_input_only: bool
    form: SynthesisForm
    inputs: list[SynthesisPin]
    outputs: list[SynthesisOutput]
    counts: SynthesisCounts
    estimated_crossings: int
    estimated_wires: int
    shared_terms: int
    shared_inverters: int
    new_circuit_id: int
    new_circuit_agent_id: str
    instance_id: int
    instance_agent_id: str
    boundary_pins: list[BoundaryPin]
    wire_action: WireAction
    connectivity: LayoutConnectivity
    pinned: list[Target]
    lock_x: list[Target]
    lock_y: list[Target]
    keep_facing: list[Target]
    origin: list[int]
    column_gap: int
    row_gap: int
    text: LayoutText
    single_fanout: EffectiveFanout
    ordered_columns: list[list[int]]
    inferred_columns: list[list[int]]
    empty_levels: list[int]
    displaced_edges: list[list[int]]
    tie_break: LayoutTieBreak
    layout_search: LayoutSearch
    placements: list[PlannedPlacement]
    cleared_wires: int
    nets: list[list[Endpoint]] | list[ReroutedNet] | list[RouteOutcome]
    columns: list[list[Target]]
    partial_columns: list[PartialColumn]
    align: list[AlignConstraint]
    distribute: list[DistributeConstraint]
    wire_warning: str
    contact_changes: list[LayoutContact]
    candidate_ids: list[int]
    group_index: int
    before: _Counts
    port_count: int
    component_count: int
    limits: PartitionLimits | None
    inference: PartitionInference
    impacts: list[CutImpact]
    inferred_fields: list[list[str]]
    ports: list[list[int]]
    exclusions: list[Exclusion]
    boundaries: list[PlannedBoundary]
    position: list[int]
    recipe: SymbolRecipe
    generated_pins: list[int]
    binding_changes: list[BindingChange]
    materialized_default: bool
    default_appearance: CircuitAppearanceSnapshot
    require_all_pins: bool
    replace_artwork: bool
    materialize_default: bool
    bounds: list[list[int]]
    interface_ports: list[InterfacePort]
    symbol: SymbolGeometry
    slots: list[AppearancePortSnapshot]
    parent_contacts: list[ParentContactDelta]
    budget: CutBudget
    extracted: list[Proposal]
    moved_components: int | list[MovedComponent] | list[ReroutePlacement]
    affected_nets: list[AffectedNet]
    removed_wires: list[WireSnapshot]
    removed_tunnels: list[RoutedTunnel]
    retained_abutments: list[RetainedAbutment]
    remove_tunnels: bool
    replace_tunnels: bool
    rerouted_nets: int
    skipped_nets: list[int]
    routing_order: list[int]
    summary: RouteSummary
    wires: list[WireSnapshot]
    tunnels: list[RoutedTunnel]
    policy: RoutingOptions
    order: Literal["request", "optimized"]
    explain: bool


class _Replay(TypedDict, total=False):
    """Available for synthesis, selective net edits and nonempty structural proposals."""

    resolved_op: (
        ExtractSubcircuitOp
        | AutoPartitionOp
        | DisconnectNetOp
        | RerouteNetsOp
        | SynthesizeCircuitOp
    )


class PlanResult(_Baseline, _Replay, _CandidateInspections):
    """Read-only proposal with a revision for explicit replay."""

    base_revision: int
    proposal: Proposal


class _TrialEvidence(TypedDict, total=False):
    """Host findings or the exact diagnostic for a rejected candidate."""

    check: CheckResult
    metrics: MetricsResult
    totals: MetricsTotals
    document: MetricsTotals
    footprint: int
    delta: dict[str, float | None]
    proposal: Proposal
    failure: ErrorInfo


class PlanTrial(_TrialEvidence):
    """One measured attempt. Totals cover entire sheets, including frozen wires."""

    name: str
    operations: tuple[PatchOp, ...]
    elapsed_ms: float


class PlanComparison(TypedDict):
    """Use guard with winner operations for explicit replay on this session."""

    guard: Guard
    baseline: PlanTrial
    ranked: list[PlanTrial]
    winner: PlanTrial | None


class _PreviewState(TypedDict, total=False):
    """Candidate state reported by a dry run."""

    projected_revision: int
    projected_dirty: bool


class _LibraryEdit(_Baseline, _PreviewState):
    """Live session metadata with projected state for previews."""

    dry_run: bool
    changed: bool
    base_revision: int


class LibraryAddResult(_LibraryEdit):
    """Imported snapshots, including helpers, and newly registered modules."""

    kind: LibraryKind
    library: CircuitLibrarySource | None
    circuits: list[ImportedCircuit]
    import_ids: dict[str, dict[str, int]]
    registered_plugins: list[PluginSourceInfo]


class LibraryUpdateResult(_LibraryEdit):
    """Upstream digest and the changes reviewed before publication."""

    library_id: str
    content_sha256: str
    preview: LibraryUpdatePreview


class LibraryDetachResult(_LibraryEdit):
    """Detached definition, promoted helpers and the removed source, if any."""

    id: int
    name: str
    promoted_helper_ids: list[int]
    pruned_library_id: str | None


class PatchResult(_Baseline, _CandidateInspections, _PreviewState):
    """One change per operation. A dry run reports the same plan without applying it."""

    dry_run: bool
    changed: bool
    identity: IdentityJournal
    changes: list[PatchChange]
    base_revision: int


RenderEndpoint: TypeAlias = ByIdEndpoint | ByAgentIdEndpoint
WorldBounds: TypeAlias = Sequence[Sequence[float]]
LayoutOverlayKind: TypeAlias = Literal[
    "overlapping_components",
    "wire_body_collisions",
    "boundary_hugging_wires",
    "dangling_wire_ends",
    "unconnected_ports",
    "crossing_points",
    "label_overlaps",
    "wire_label_collisions",
]


class _HighlightLabel(TypedDict, total=False):
    """Optional single-line badge of up to 64 characters."""

    label: str


class HighlightBox(_HighlightLabel):
    """Mark a world rectangle from its minimum and maximum corners."""

    bounds: WorldBounds


class MemoryView(TypedDict):
    """Show up to eight words from address on this RAM in one live render."""

    target: Reference
    address: int


class RenderFocus(TypedDict, total=False):
    """Frame the union of selected components, logical nets, region and markers."""

    components: Sequence[Reference]
    endpoints: Sequence[RenderEndpoint]
    region: WorldBounds
    diagnostics: bool


class RenderOverlays(TypedDict, total=False):
    """Select findings and highlights in the rendered circuit definition."""

    layout: Sequence[LayoutOverlayKind]
    labels: LabelMode
    electrical: bool
    electrical_scope: CheckScope
    highlight_components: Sequence[Reference]
    highlight_nets: Sequence[RenderEndpoint]
    highlight_boxes: Sequence[HighlightBox]


class OverlayCounts(TypedDict):
    """Overlay shapes per category, either generated or visible."""

    overlapping_components: int
    wire_body_collisions: int
    boundary_hugging_wires: int
    dangling_wire_ends: int
    unconnected_ports: int
    crossing_points: int
    label_overlaps: int
    wire_label_collisions: int
    electrical_errors: int
    electrical_warnings: int
    highlight_components: int
    highlight_nets: int
    highlight_boxes: int
    total: int


class TextOverlap(TypedDict):
    """Positive-area intersection of two rendered text boxes in world units."""

    a_text: str
    b_text: str
    bounds: list[list[float]]


_VisualSegment = TypedDict("_VisualSegment", {"from": list[float], "to": list[float]})


class WireTextCollision(_VisualSegment):
    """Rendered text bounds and the portion of a wire inside them."""

    wire_id: int
    text: str
    bounds: list[list[float]]


class VisualInspection(TypedDict):
    """Full unit-zoom circuit text counts with up to 64 examples per list."""

    text_count: int
    text_overlap_count: int
    text_overlaps: list[TextOverlap]
    wire_text_collision_count: int
    wire_text_collisions: list[WireTextCollision]
    truncated: bool


class _RenderAnnotations(TypedDict, total=False):
    """Optional marker counts, electrical scope and full-scene text inspection."""

    overlay_counts: OverlayCounts
    visible_overlay_counts: OverlayCounts
    omitted_overlays: int
    clipped_captions: int
    overlay_electrical_scope: CheckScope
    visual_inspection: VisualInspection


class RenderResult(_RenderAnnotations):
    """Published PNG, its pixel dimensions and the captured circuit and clock."""

    path: str
    sha256: str
    bytes: int
    width: int
    height: int
    world_viewport: list[list[float]]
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


class ComponentTarget(TypedDict, total=False):
    """Select by id, agent_id or label and optionally narrow by catalog kind."""

    kind: str
    id: int
    agent_id: str
    label: str
    path: Sequence[Selector]


class SignalTarget(ComponentTarget, total=False):
    """Select a named or indexed signal port on a component."""

    port: int | str


TargetDict: TypeAlias = SignalTarget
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


class BreakpointHit(TypedDict):
    """A newly active breakpoint at a settled boundary, including both observed words."""

    instance_path: list[int]
    component: int
    label: str
    message: str
    mode: BreakpointMode
    actual: SignalValue
    expected: SignalValue
    hit_count: int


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


class _InstrumentState(TypedDict, total=False):
    """Live Reset Pulse count or Breakpoint level in the selected instance."""

    remaining_ticks: int
    active: bool


class ComponentState(Reading, _InstrumentState):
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


FaultReason: TypeAlias = Literal[
    "topology",
    "hierarchy_requires_project",
    "invalid_project",
    "plugin",
    "propagation_limit",
]
StateScope: TypeAlias = Literal["root", "selected"]
SignalIssueKind: TypeAlias = Literal["x", "e", "width_mismatch"]


ExplainDetail: TypeAlias = Literal["full", "summary"]
ExplainHistoryMode: TypeAlias = Literal["none", "recent"]
ExplainSelection: TypeAlias = Literal["strict", "first_unmatched_leaf"]
ExplanationStop: TypeAlias = Literal[
    "rom", "storage", "opaque_plugin", "external_input", "source", "pull",
    "splitter_alias", "width_mismatch", "floating_input", "missing_binding",
    "unavailable_bit", "max_depth", "max_nodes", "work_limit",
]
SelectionStop: TypeAlias = Literal[
    "no_signal_target", "ambiguous_watch_targets", "ambiguous_deadline_leaves"
]


class SignalPortCandidate(TypedDict):
    """One explicit terminal choice for an ambiguous signal selector."""

    index: int
    name: str
    role: PortRole
    bits: int | None


class ExplanationCandidate(TypedDict):
    """Zero-based deadline leaf index and its original target."""

    index: int
    target: Watch


class CaptureWatch(SignalTarget, total=False):
    """A capture-only terminal selector with an optional edge summary alias."""

    alias: str


class CaptureConfig(TypedDict, total=False):
    """Keep recent boundaries and optionally retain changes across quiet ticks."""

    window: int
    watch: Sequence[Watch | CaptureWatch]
    abnormal_changes: bool
    mode: Literal["incremental", "full_scan"]
    path: Sequence[Selector]
    scope: Literal["circuit", "subtree"]
    max_changes: int
    edge_summary: bool
    max_edges: int
    include_table: bool


class CaptureTerminal(TypedDict):
    """Resolved port identity within the runtime's fixed hierarchy."""

    path: list[int]
    circuit: int
    component: int
    port: int


class _BoundaryTime(TypedDict):
    """Committed time and pending work. Relative ticks apply to a run."""

    generation: int
    tick: int
    relative_tick: int | None
    step: int
    pending: bool
    settled: bool


class CaptureBoundary(_BoundaryTime):
    """Four-state binary values in capture watch order."""

    values: list[str]


class _Transition(_BoundaryTime, CaptureTerminal):
    """Committed binary values. An abnormal baseline has no earlier value."""

    before: str | None
    after: str


class AbnormalChange(_Transition):
    """A change in X or E bit positions or a width mismatch."""

    kind: Literal["entered", "changed", "cleared"]
    issue: SignalIssueKind
    issues_before: list[SignalIssueKind]
    issues_after: list[SignalIssueKind]


class EdgeSignalSummary(CaptureTerminal):
    """A watch's identity, binary endpoints and total transitions since the baseline."""

    index: int
    display_name: str
    label: str
    port_name: str
    bits: int
    initial: str
    final: str
    transitions: int


class SignalEdge(TypedDict):
    """One change in four-state binary, indexed into EdgeSummary.signals."""

    signal: int
    before: str
    after: str


class EdgeEvent(_BoundaryTime):
    """Changes at one committed boundary, in watch order."""

    changes: list[SignalEdge]


class _EdgeTable(TypedDict, total=False):
    """Compact text included only when include_table is true."""

    table: str


class EdgeSummary(_EdgeTable):
    """Sparse events and cumulative counters, including evicted transitions."""

    signals: list[EdgeSignalSummary]
    initial_stamp: _BoundaryTime
    events: list[EdgeEvent]
    boundaries_observed: int
    total_edges: int
    retained_edges: int
    dropped_edges: int
    max_edges: int
    truncated: bool


class _CaptureEdges(TypedDict, total=False):
    """Present only when edge_summary is enabled."""

    edge_summary: EdgeSummary


class CaptureSummary(_CaptureEdges):
    """Bounded runtime observations in chronological order."""

    window: int
    retained_boundaries: int
    truncated: bool
    watch: list[CaptureTerminal]
    boundaries: list[CaptureBoundary]
    abnormal_changes: list[AbnormalChange]
    max_changes: int
    mode: Literal["incremental", "full_scan"]
    scope_instances: int
    total_ports: int
    scanned_ports: int
    scan_truncated: bool
    window_evicted: bool
    changes_dropped: int
    total_abnormal_changes: int


class _ChangeIssues(TypedDict, total=False):
    """Present when a graph transition comes from the abnormal port scan."""

    issue: SignalIssueKind
    issues_before: list[SignalIssueKind]
    issues_after: list[SignalIssueKind]


class HistoryTransition(_Transition, _ChangeIssues):
    """Graph nodes sharing the observed terminal, without causal attribution."""

    change_kind: Literal["entered", "changed", "cleared"]
    node_ids: list[int]


class ExplanationHistory(TypedDict):
    """Evidence from this runtime's retained boundaries and watched changes."""

    mode: Literal["recent"]
    evidence: Literal["bounded_committed_history"]
    capture_enabled: bool
    window: int
    retained_boundaries: int
    truncated: bool
    target_transitions: list[HistoryTransition]
    related_transitions: list[HistoryTransition]


class _ExplanationExtras(TypedDict, total=False):
    """Optional recent history and automatic traversal attempt count."""

    history: ExplanationHistory
    budget_attempts: int


class TopologyDetail(TypedDict):
    """Stable topology boundary at the faulting component."""

    reason: Literal[
        "external_input",
        "state",
        "interaction",
        "plugin",
        "hierarchy",
        "unsupported_component",
        "width_mismatch",
        "feedback",
    ]


class _FaultDetail(TypedDict, total=False):
    """Fields supplied when Stable identifies the component or topology boundary."""

    component: int
    topology: TopologyDetail


class RuntimeFault(_FaultDetail):
    """Execution failure at a numeric instance path relative to the simulation root."""

    reason: FaultReason
    path: list[int]
    message: str


class ExecutionReport(TypedDict):
    """Stable work counters and propagation status at the reported boundary."""

    batches: int
    evaluations: int
    instances: int
    inlined_instances: int
    compiled_nodes: int
    folded_nodes: int
    state_samples: int
    sampled_components: int
    evaluated_plugins: int
    sampled_plugins: int
    evaluated_memories: int
    pending_count: int
    pending: bool
    settled: bool
    limited: bool


class _ObserveOptions(TypedDict, total=False):
    """Only state accepts a continuation cursor from the same live boundary."""

    scope: Literal["circuit", "subtree"]
    limit: int
    cursor: str


class ObserveRequest(_ObserveOptions):
    """Filter resolved ports by a nonempty set of four-state issues."""

    issues: Sequence[SignalIssueKind]


class _Continuation(TypedDict, total=False):
    """Present when a live observation has another page."""

    next_cursor: str


class ObservationPage(_Continuation):
    """Bounded issue count and optional continuation for a live simulation."""

    limit: int
    returned: int
    truncated: bool


class _Report(TypedDict, total=False):
    """Retained on faults and available on request or with an observation."""

    report: ExecutionReport


class _Outcome(TypedDict):
    """Every runtime projection explicitly identifies a fault or its absence."""

    fault: RuntimeFault | None


class _Runtime(_Outcome):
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

    issue: SignalIssueKind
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
    """Optional scoped issues and page metadata."""

    issues: list[SignalIssue]
    observation: ObservationPage


class _Projection(_Runtime, _Observation):
    """Runtime diagnostics and document main, which can differ from root."""

    settled: bool
    path: list[InstanceInfo]
    circuit: ScopedCircuit
    main: int
    diagnostics: list[RuntimeDiagnostic]
    breakpoint_hits: list[BreakpointHit]
    active_breakpoints: list[int]
    reset_pulse_remaining: dict[str, int]


class _Readings(TypedDict, total=False):
    """Compact watch requests replace pins and probes with ordered watch entries."""

    pins: list[Reading]
    probes: list[Reading]
    watch: list[WatchEntry]


class SimStateResult(_Projection, _Readings, _Report, total=False):
    """Full state includes components and wires. With watch, read watch entries in order."""

    capture: CaptureSummary
    inputs: list[Reading]
    components: list[ComponentState]
    wires: list[WireState]
    plugins: list[PluginStatus]


class SimOpenResult(SimStateResult):
    """Initial state. A false created flag means an existing runtime was retained."""

    opened: bool
    created: bool


class _Reason(TypedDict, total=False):
    """Optional reason for a control outcome."""

    reason: str


class ControlResult(_Reason, _Outcome, _Report, _Observation):
    """Whether a stimulus changed the runtime, plus its full resulting state."""

    enabled: bool
    settled: bool
    pending_count: int
    session_id: str
    action: str
    changed: bool
    breakpoint_hits: list[BreakpointHit]
    stop_reason: Literal["breakpoint"] | None
    state: SimStateResult


class _Checkpoint(_Runtime, _Report):
    """Settled execution summary associated with a local checkpoint handle."""

    checkpoint_id: str
    root_name: str


class _Label(TypedDict, total=False):
    """Optional caller-supplied checkpoint description."""

    label: str


class _DocumentCheckpoint(TypedDict):
    """Original revision, main definition ID and definition count."""

    checkpoint_id: str
    saved_revision: int
    main: int
    circuits: int


class ProjectCheckpointInfo(_DocumentCheckpoint, _Label):
    """One retained document and its estimated memory charge."""

    bytes: int


class ProjectCheckpointResult(ProjectCheckpointInfo, _Baseline):
    """Document handle and number of checkpoints retained in this session."""

    checkpoints: int


class ProjectCheckpointsResult(TypedDict):
    """Document checkpoints in creation order."""

    session_id: str
    checkpoints: list[ProjectCheckpointInfo]
    total_bytes: int
    count: int


class ProjectRestoreResult(_DocumentCheckpoint, _Baseline):
    """Restored document with a fresh revision and the current save baseline."""

    restored: Literal[True]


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

    capture: CaptureSummary
    trace: list[TraceSample]
    recent_trace: list[TraceSample]
    deadline: Deadline
    matched_condition: Condition
    state: SimStateResult
    vcd: VcdResult


class SimRunResult(_Projection, _Readings, _RunExtras):
    """Compact final state, run duration in ticks and the condition that stopped execution."""

    ticks_advanced: int
    stop_reason: Literal["propagation_limit", "condition_matched", "tick_limit", "fault", "breakpoint"]
    report: ExecutionReport


class TestWatch(TypedDict):
    """Final signal readings of an isolated test."""

    signals: list[WatchEntry]


class ExplanationOptions(TypedDict, total=False):
    """Optional signal and traversal budgets to use before disposing of a failed case."""

    detail: ExplainDetail
    history: ExplainHistoryMode
    selection: ExplainSelection
    target: Watch
    path: Sequence[Selector]
    bits: Sequence[int]
    max_depth: int
    max_nodes: int
    expand_budget: bool


OnFailure: TypeAlias = bool | ExplanationOptions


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
    stop: ExplanationStop | None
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


class _Explanation(_ExplanationExtras):
    """Target, runtime position and traversal limits shared by both projections."""

    resolved_target: ResolvedSignal
    bits: list[int]
    tick: int
    step: int
    pending_count: int
    pending: bool
    settled: bool
    max_depth: int
    max_nodes: int
    truncated: bool
    truncation: list[Literal["max_depth", "max_nodes", "work_limit"]]


class SignalExplanation(_Explanation):
    """Bounded upstream graph of an already committed signal."""

    roots: list[int]
    nodes: list[ExplanationNode]
    edges: list[ExplanationEdge]


class _ExplanationFault(TypedDict, total=False):
    """The committed plugin error, when available."""

    fault: str


class ExplanationBoundary(CaptureTerminal, _ExplanationFault):
    """Stop reason and resolved values in the same order as the bit indices."""

    kind: str
    stop: ExplanationStop
    bits: list[int]
    resolved_values: list[Literal["0", "1", "X", "E"]]


class ExplanationFinding(CaptureTerminal, _ExplanationFault):
    """Electrical or plugin evidence for a single scoped terminal bit."""

    bit: int
    finding: Literal[
        "conflicting_drives", "conflicting_pulls", "error_pull", "floating_input",
        "no_active_drive", "width_mismatch", "plugin_fault",
    ]


class SuggestedBudget(TypedDict):
    """Next traversal limits capped at depth 32 and 512 nodes."""

    max_depth: int
    max_nodes: int


class _Suggestion(TypedDict, total=False):
    """Present only when the traversal was truncated."""

    suggested_budget: SuggestedBudget


class SignalExplanationSummary(_Explanation, _Suggestion):
    """Compact stop and finding evidence from the same traversal as full detail."""

    node_count: int
    edge_count: int
    boundaries: list[ExplanationBoundary]
    findings: list[ExplanationFinding]


class _FailureFields(TypedDict, total=False):
    """Evidence depends on the failed operation."""

    explanation: SignalExplanation | SignalExplanationSummary
    explanation_stop: SelectionStop
    explanation_candidates: list[ExplanationCandidate]
    explanation_error: ErrorInfo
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
    assertion: AssertOp | AssertMemoryOp | RunOp
    message: str
    expected: int | str | list[int] | Condition
    actual: SignalValue | list[int] | bool
    recent_trace: list[TraceSample]


class _TestEvidence(TypedDict, total=False):
    """Recent watched samples and outcomes for executed run predicates."""

    capture: CaptureSummary
    trace: list[TraceSample]
    deadlines: list[Deadline]


class SimTestResult(_TestEvidence, _Outcome, _Report, _Observation):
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
    details: ErrorDetails


class _Case(TypedDict):
    """Position and status are present even for skipped cases."""

    index: int
    status: Literal["passed", "failed", "error", "skipped"]
    passed: bool


class CaseResult(_Case, _TestEvidence, _Report, _Observation, total=False):
    """One batch entry with either test results, a tool error or skipped status."""

    name: str
    error: ErrorInfo
    fault: RuntimeFault | None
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


PinMatchMode: TypeAlias = Literal["labels", "order", "explicit"]
EquivalenceStrategy: TypeAlias = Literal["binary", "sampled", "vectors"]
TruthTableStrategy: TypeAlias = Literal["binary", "vectors"]
PinMap: TypeAlias = Mapping[str, Selector | Mapping[str, Selector]]


class VectorCounts(TypedDict):
    """Generated patterns, X/E corners, random samples and supplied assignments."""

    binary: int
    corners: int
    samples: int
    explicit_vectors: int


class _Verification(TypedDict):
    """Coverage and admission estimates for a read-only combinational request."""

    session_id: str
    engine: Literal["bitslice64"]
    total_input_bits: int
    free_input_bits: int
    four_state_corners: bool
    planned_total: int
    planned_vectors: VectorCounts
    max_evaluated: int
    within_budget: bool
    work_estimate: int
    within_work_budget: bool


class _PlanOnly(TypedDict):
    """A validated plan has no evaluation evidence."""

    plan_only: Literal[True]
    evaluated_vectors: Literal[0]


class _Evaluated(TypedDict):
    """Actual coverage may end early after a counterexample."""

    plan_only: Literal[False]
    evaluated_vectors: int


class _Probes(TypedDict, total=False):
    """Probe columns used when there are no output Pins."""

    output_probes: list[PinInfo]


class _TruthTable(_Verification, _Probes):
    """Selected circuit, columns, strategy and materialization limit."""

    circuit: CircuitInfo
    input_pins: list[PinInfo]
    output_pins: list[PinInfo]
    strategy: TruthTableStrategy
    max_rows: int


class TruthTablePlan(_TruthTable, _PlanOnly):
    """Requested truth table with cost estimates and no rows."""


class TruthTableResult(_TruthTable, _Evaluated):
    """Ordered rows and whether any matching rows were omitted."""

    returned_rows: int
    truncated: bool
    rows: list[TruthRow]


class Counterexample(TypedDict):
    """First differing vector with both output maps and mismatched names."""

    inputs: dict[str, int | str]
    outputs_a: dict[str, SignalValue]
    outputs_b: dict[str, SignalValue]
    differing_outputs: list[str]


class OutputDifference(TypedDict):
    """Paired output names and zero-based bit positions counted from the LSB."""

    a: str
    b: str
    bit_indices: list[int]


class Replay(Counterexample):
    """Indexed differing vector with output pair and bit details."""

    vector_index: int
    differences: list[OutputDifference]


class _Difference(TypedDict, total=False):
    """A failed equivalence check provides a replayable counterexample."""

    counterexample: Counterexample


class ComparedCircuit(CircuitInfo, _Probes, total=False):
    """Comparison target with path when another project supplied the definition."""

    path: str


class PinPairing(TypedDict):
    """Two equally wide pins or probes in their respective circuit namespaces."""

    a: str
    b: str
    id_a: int
    id_b: int
    bits: int


class PinPairings(TypedDict):
    """Matched columns in the first circuit's order."""

    inputs: list[PinPairing]
    outputs: list[PinPairing]


class _Sampling(TypedDict, total=False):
    """Only sampled comparisons have a random seed."""

    seed: int


class _Equivalence(_Verification, _Sampling):
    """Resolved comparison interface and coverage strategy."""

    strategy: EquivalenceStrategy
    match: PinMatchMode
    pairings: PinPairings
    circuit_a: ComparedCircuit
    circuit_b: ComparedCircuit


class EquivalencePlan(_Equivalence, _PlanOnly):
    """A comparison plan with resolved pairs and no equivalence verdict."""


class EquivalenceResult(_Equivalence, _Evaluated, _Difference):
    """Inspect proof for the scope of a match or a replayable mismatch."""

    counterexamples: list[Replay]
    vector_counts: VectorCounts
    equivalent: bool
    proof: Literal["exhaustive", "sampled", "vectors", "counterexample"]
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


class MemoryWriteResult(_ScopedComponent, _Outcome, _Report, _Observation):
    """Modified RAM instance and propagation counters after a runtime edit."""

    breakpoint_hits: list[BreakpointHit]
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
    position: list[int]


class RouteSearch(TypedDict):
    """Final search window and cumulative work on the failed leg."""

    window: list[list[int]]
    pops_used: int
    pop_limit: int


class PlacementFailure(AttemptEvidence, total=False):
    """Placement candidate evidence returned by placement_blocked."""

    field_path: str
    op_index: int
    phase: str
    reason: str
    group_index: int
    circuit: int
    side: str
    position: list[int]
    bounds: list[list[int]]
    radius: int


class StubBlocker(TypedDict):
    """The obstruction on a tunnel stub's first grid step."""

    reason: str
    component_id: int | None
    wire_id: int | None
    point: list[int]


StubStatus: TypeAlias = Literal["free"] | StubBlocker


class StubDirections(TypedDict):
    """Immediate stub clearance by world direction."""

    east: StubStatus
    south: StubStatus
    west: StubStatus
    north: StubStatus


class _StubEscape(TypedDict, total=False):
    """Smallest clear longer stub found by the diagnostic probe."""

    min_clear_offset: int
    clear_direction: Facing


class StubSummary(_StubEscape):
    """Failing terminal and local escape directions before the trial log."""

    component: int
    port: int
    point: list[int]
    directions: StubDirections
    free_directions: list[Facing]


class BlockingComponent(TypedDict):
    """Rejected steps attributed to one component."""

    component_id: int
    kind: str
    bounds: list[list[int]]
    hits: int


class BlockerSummary(TypedDict):
    """Ranked evidence aggregated before raw blocker sampling."""

    reason: str
    top_components: list[BlockingComponent]
    blocked_port_directions: list[Facing]
    affected_neighbor_nets: list[int]
    suggestion: str


class RouteFailure(AttemptEvidence, _Lane, total=False):
    """Available evidence depends on the routing phase and failure kind."""

    label_hit: WireLabelCollision
    phase: str
    op_index: int
    attribution: Literal["exact", "joint", "aggregate", "request"]
    op_indices: list[int]
    constraint_op_index: int
    subjects: list[IdentityObject]
    boundary_index: int
    group_index: int
    side: str
    segment_index: int
    spine_index: int
    segment: list[list[int]]
    actual: int | str | None
    limit: int
    expected: JsonValue
    received: JsonValue
    field: str
    field_path: str
    circuit: int
    ports: list[list[int]]
    net_index: int
    request_index: int
    trial_index: int
    tap_index: int
    tap_at: list[int]
    endpoint: Endpoint
    selector: Endpoint | ItemSelector | _LocalOwner | _AliasOwner | _PersistentOwner
    endpoint_index: int
    waypoint_index: int
    conflict_point: list[int]
    leg: dict[str, list[int] | None]
    blocked_nets: list[int]
    reason: str
    search: RouteSearch
    stub: StubSummary
    blocker_summary: BlockerSummary
    dangling_ends: list[DanglingWireEnd]
    suggested_trunk: dict[Literal["x", "y"], int] | list[list[int]]


class SegmentWitness(_WireEnds):
    """A measured segment in the candidate, which may have no committed ID."""

    id: int


class OmittedComponent(TypedDict):
    """Unpinned component missing from exhaustive layout columns."""

    id: int
    kind: str
    label: str


class ErrorDetails(
    RouteFailure, _Report, _Observation, _RunExtras, _Readings, total=False
):
    """Typed failure context. Evidence varies with the validator and tool."""

    enabled: bool
    pending_count: int
    settled: bool
    recovery_hints: list[Literal["restore_checkpoint", "reset_then_settle_or_enable"]]
    strategy: EquivalenceStrategy
    match: PinMatchMode
    free_input_bits: int
    total_input_bits: int
    planned_total: int
    planned_vectors: VectorCounts
    max_evaluated: int
    max_rows: int
    within_budget: bool
    work_estimate: int
    within_work_budget: bool
    vector: int
    fault: RuntimeFault | None
    ticks: int
    ticks_advanced: int
    stop_reason: Literal["tick_limit", "fault", "propagation_limit"]
    step_index: int
    setup_index: int
    case_index: int
    relative_tick: int
    tick: int
    explanation: SignalExplanation | SignalExplanationSummary
    explanation_stop: SelectionStop
    explanation_candidates: list[ExplanationCandidate]
    explanation_error: ErrorInfo
    capture_error: ErrorInfo
    candidates: list[SignalPortCandidate] | list[InstanceInfo]
    coordinate: float
    nearest: list[int]
    axis: Literal["x", "y"]
    pin: int
    conflicting_pin: int
    missing_pins: list[int]
    foreign_pins: list[int]
    wire_count: int
    axes: list[Literal["x", "y"]]
    bounds: list[list[int]] | list[list[list[int]]]
    selector_paths: list[str]
    omitted: list[OmittedComponent]
    hint: str
    layout_search: LayoutSearch
    component_ids: list[int]
    segments: list[SegmentWitness]
    definition: int
    limit_bytes: int
    used_bytes: int
    requested_bytes: int
    net_id: int
    address: int
    word_index: int
    cell_index: int


class CliError(Exception):
    """A protocol failure. Inspect details for the operation index or candidates."""

    code: str
    message: str
    details: ErrorDetails

    def __init__(
        self, code: str, message: str, details: ErrorDetails | None = None
    ) -> None:
        """Store a stable code, diagnostic message and optional details such as op_index."""
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message
        self.details = details or {}

    def placement_details(self) -> PlacementFailure | None:
        """Return evidence for a failed instance placement."""
        return (
            cast(PlacementFailure, self.details)
            if self.code == "placement_blocked"
            else None
        )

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
    """Soft routing thresholds require a policy that uses them."""

    max_wire_span: int
    max_crossings: int
    max_fanout_direct: int


class RoutingOptions(_RoutingLimits, _RouteAvoidance, total=False):
    """Serialized routing options."""

    tunnel_policy: TunnelPolicy
    zero_tunnel: bool
    forbid_dangling: bool
    preset: RoutingPreset
    congestion_passes: int


class _SheetLimits(TypedDict, total=False):
    """Optional partition budgets."""

    max_components_per_sheet: int
    max_external_ports: int


class SubcircuitOptions(_SheetLimits, total=False):
    """Serialized partitioning switch and size limits."""

    auto_subcircuits: bool


class AuthoringOptions(TypedDict, total=False):
    """Nested routing and partition options sent to auto_partition."""

    routing: RoutingOptions
    subcircuits: SubcircuitOptions


@dataclass
class RoutingPolicy:
    """Routing defaults for connections, batches and extraction. Never tunnels unless enabled by tunnel_policy.

    Routing quality defaults to "legacy". Choose "tidy" for bounded crossing
    tradeoffs. With estimated or measured text, label_policy defaults to hard.
    Soft text incurs an entry and distance cost. Set forbid_unrelated_label_hits
    for a final normalized-net check. MetricsOptions.quality is a separate bool.
    Span 100–100000, crossings 0–500, direct fanout 2–64, passes 1–16.
    RoutingPolicy(tunnel_policy="auto", max_wire_span=800) allows long nets
    to use tunnels. The zero_tunnel preset always forces wires."""

    tunnel_policy: TunnelPolicy = "never"
    preset: RoutingPreset = "balanced"
    max_wire_span: int | None = None
    max_crossings: int | None = None
    max_fanout_direct: int | None = None
    congestion_passes: int = 4
    zero_tunnel: bool = False
    avoid_labels: LabelAvoidance = "none"
    keepouts: Sequence[KeepoutRect] | None = None
    forbid_dangling: bool = False
    label_policy: LabelPolicy | None = None
    quality: RouteQuality = "legacy"
    forbid_unrelated_label_hits: bool = False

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
        if self.quality != "legacy":
            result["quality"] = self.quality
        if self.label_policy is not None:
            result["label_policy"] = self.label_policy
        if self.forbid_unrelated_label_hits:
            result["forbid_unrelated_label_hits"] = True
        if self.avoid_labels != "none":
            result["avoid_labels"] = self.avoid_labels
        if self.keepouts is not None:
            result["keepouts"] = self.keepouts
        if self.forbid_dangling:
            result["forbid_dangling"] = True
        if self.zero_tunnel:
            result["zero_tunnel"] = True
        return result

    @classmethod
    def from_dict(cls, data: RoutingOptions) -> RoutingPolicy:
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
    def from_dict(cls, data: SubcircuitOptions) -> SubcircuitPolicy:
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
    def from_dict(cls, data: AuthoringOptions) -> AuthoringPolicy:
        """Construct from protocol fields. The host validates numeric limits when applying the patch."""
        return cls(
            routing=RoutingPolicy.from_dict(data["routing"])
            if "routing" in data
            else RoutingPolicy(),
            subcircuits=SubcircuitPolicy.from_dict(data["subcircuits"])
            if "subcircuits" in data
            else SubcircuitPolicy(),
        )


def _supplied(**fields: object) -> dict[str, object]:
    # Protocol 2 distinguishes an omitted argument from explicit JSON null.
    return {key: value for key, value in fields.items() if value is not None}


def _unique_object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    value = dict(pairs)
    if len(value) != len(pairs):
        raise ValueError("Duplicate field in CLI reply.")
    return value


def _decode_plan_counts(data: dict[str, Any]) -> None:
    # The wire uses hexadecimal for plans wider than a JSON u64.
    if isinstance(data.get("planned_total"), str):
        data["planned_total"] = int(data["planned_total"], 16)
        counts = data["planned_vectors"]
        counts["binary"] = int(counts["binary"], 16)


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
        library_config: File | None = None,
        wasm_cache: File | None = None,
        memory_limit_mib: int | None = None,
    ) -> None:
        """Spawn slew-cli serve with optional path confinement, library preferences, private Wasm cache and memory budget in MiB."""
        command = [str(binary)]
        for flag, value in (
            ("--root", root),
            ("--library-config", library_config),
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

    def _exchange(self, request: dict[str, object]) -> dict[str, Any]:
        raw = json.dumps(
            request,
            default=lambda v: dict(v) if isinstance(v, Mapping) else os.fspath(v),
            allow_nan=False,
            separators=(",", ":"),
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
            if request.get("tool") in ("simulation_truth_table", "circuit_equivalence"):
                _decode_plan_counts(reply["data"])
            return cast(dict[str, Any], reply["data"])
        if reply.get("ok") is False and set(reply) == {"protocol", "ok", "error"}:
            error = reply["error"]
            if (
                isinstance(error, dict)
                and set(error) == {"code", "message", "details"}
                and isinstance(error["code"], str)
                and isinstance(error["message"], str)
                and isinstance(error["details"], dict)
            ):
                if request.get("tool") in ("simulation_truth_table", "circuit_equivalence"):
                    _decode_plan_counts(error["details"])
                raise CliError(
                    error["code"],
                    error["message"],
                    cast(ErrorDetails, error["details"]),
                )
        raise CliError("invalid_json", "Malformed CLI reply envelope.")

    def call(self, tool: str, /, **arguments: Any) -> Mapping[str, Any]:
        """Pass the tool name positionally and supply named protocol arguments."""
        return self._exchange({"protocol": 2, "tool": tool, "arguments": arguments})

    def library_catalog(self, kind: LibraryKind | None = None) -> LibraryCatalog:
        """Discover libraries across the configured and bundled search tiers."""
        return cast(LibraryCatalog, self.call("library_catalog", **_supplied(kind=kind)))

    def bundle_inspect(self, path: File) -> BundleSummary:
        """Validate a portable project and all dependencies without installing files."""
        return cast(BundleSummary, self.call("bundle_inspect", path=path))

    def import_bundle(
        self,
        path: File,
        destination_dir: File,
        *,
        mode: BundleDependencyMode = "local",
        store_dir: File | None = None,
        project_name: str | None = None,
        force: bool = False,
    ) -> BundleImportResult:
        """Publish a validated project with adjacent or globally installed dependencies."""
        return cast(
            BundleImportResult,
            self.call(
                "bundle_import",
                path=path,
                destination_dir=destination_dir,
                mode=mode,
                force=force,
                **_supplied(store_dir=store_dir, project_name=project_name),
            ),
        )

    @overload
    def component_catalog(
        self, kind: str | None = None, *, compact: bool = False
    ) -> ComponentCatalogResult:
        """Read built-in properties and behavior, optionally for one name or alias."""

    @overload
    def component_catalog(
        self, kind: None = None, *, wasm: File, compact: Literal[False] = False
    ) -> PluginCatalogResult:
        """Read tool protocols and validators from a Wasm module."""

    def component_catalog(
        self,
        kind: str | None = None,
        *,
        compact: bool = False,
        wasm: File | None = None,
    ) -> ComponentCatalogResult | PluginCatalogResult:
        """Read built-in descriptions or a Wasm catalog."""
        if wasm is not None:
            if kind is not None or compact:
                raise ValueError("Use wasm without kind or compact.")
            return cast(
                PluginCatalogResult, self.call("component_catalog", wasm=str(wasm))
            )
        return cast(
            ComponentCatalogResult,
            self.call(
                "component_catalog", **_supplied(kind=kind, compact=compact or None)
            ),
        )

    catalog = component_catalog

    def plugin_catalog(self, path: File) -> PluginCatalogResult:
        """Read a Wasm manifest, including local tool bounds and sizes."""
        return cast(PluginCatalogResult, self.call("plugin_catalog", path=path))

    def geometry_variants(
        self,
        kind: BuiltinKind | str | None = None,
        *,
        properties: Mapping[str, object] | None = None,
        facing: Facing | None = None,
        wasm: File | None = None,
        tool: str | None = None,
        labels: LabelMode = "estimated",
        peers: Sequence[GeometryPeer] = (),
        locks: Sequence[OrientationField] = (),
    ) -> GeometryVariants:
        """Enumerate bounded alternatives without editing. Peer targets are relative offsets."""
        args = _supplied(
            kind=kind,
            properties=properties,
            facing=facing,
            wasm=wasm,
            tool=tool,
            labels=labels,
            peers=peers,
            locks=locks,
        )
        return cast(GeometryVariants, self.call("geometry_variants", **args))

    def component_geometry(
        self,
        kind: BuiltinKind | str | None = None,
        *,
        properties: Mapping[str, object] | None = None,
        facing: Facing | None = None,
        wasm: File | None = None,
        tool: str | None = None,
        labels: LabelMode = "estimated",
    ) -> ComponentGeometry:
        """Measure a built-in kind or a wasm/tool pair before placement. Plugin values are strings."""
        return self._geometry(
            kind=kind,
            properties=properties,
            facing=facing,
            wasm=wasm,
            tool=tool,
            labels=labels,
        )

    geometry = component_geometry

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

    @overload
    def catalog(
        self, kind: str | None = None, *, compact: bool = False
    ) -> ComponentCatalogResult:
        """Read built-in properties and behavior, optionally for one name or alias."""

    @overload
    def catalog(
        self, kind: None = None, *, wasm: File, compact: Literal[False] = False
    ) -> PluginCatalogResult:
        """Read tool protocols and validators from a Wasm module."""

    def catalog(
        self,
        kind: str | None = None,
        *,
        compact: bool = False,
        wasm: File | None = None,
    ) -> ComponentCatalogResult | PluginCatalogResult:
        """Read built-in descriptions or a Wasm catalog."""
        if wasm is not None:
            if kind is not None or compact:
                raise ValueError("Use wasm without kind or compact.")
            return self.client.catalog(wasm=wasm)
        return self.client.catalog(kind=kind, compact=compact)

    def geometry_variants(
        self,
        kind: BuiltinKind | str | None = None,
        *,
        circuit: Selector | None = None,
        properties: Mapping[str, object] | None = None,
        facing: Facing | None = None,
        wasm: File | None = None,
        tool: str | None = None,
        labels: LabelMode = "estimated",
        peers: Sequence[GeometryPeer] = (),
        locks: Sequence[OrientationField] = (),
    ) -> GeometryVariants:
        """Enumerate bounded alternatives without editing. Peer targets are relative offsets."""
        args = _supplied(
            session=self.session_id if circuit is not None else None,
            circuit=circuit,
            kind=kind,
            properties=properties,
            facing=facing,
            wasm=wasm,
            tool=tool,
            labels=labels,
            peers=peers,
            locks=locks,
        )
        return cast(GeometryVariants, self.client.call("geometry_variants", **args))

    def component_geometry(
        self,
        kind: BuiltinKind | str | None = None,
        *,
        circuit: Selector | None = None,
        properties: Mapping[str, object] | None = None,
        facing: Facing | None = None,
        wasm: File | None = None,
        tool: str | None = None,
        labels: LabelMode = "estimated",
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
            labels=labels,
        )

    geometry = component_geometry

    def checkpoint(self, label: str | None = None) -> ProjectCheckpointResult:
        """Keep the current document across edits until this session closes."""
        return cast(
            ProjectCheckpointResult,
            self.call("project_checkpoint", **_supplied(label=label)),
        )

    def checkpoints(self) -> ProjectCheckpointsResult:
        """List document checkpoints and their memory charges in creation order."""
        return cast(ProjectCheckpointsResult, self.call("project_checkpoints"))

    def restore(
        self, checkpoint_id: str, *, guard: Guard | None = None
    ) -> ProjectRestoreResult:
        """Restore a document at a fresh revision and discard the live simulation."""
        return cast(
            ProjectRestoreResult,
            self.call(
                "project_restore", checkpoint_id=checkpoint_id, **_supplied(guard=guard)
            ),
        )

    @overload
    def snapshot(
        self,
        circuit: Selector | None = None,
        *,
        fields: Sequence[str] | None = None,
        detail: Literal["full"] | None = None,
        region: Region | None = None,
        kinds: Sequence[str] | None = None,
        label_contains: str | None = None,
        neighborhood: NeighborhoodQuery | None = None,
    ) -> ProjectSnapshot:
        """Read full component records. Include "artwork" in fields for ordered shapes."""

    @overload
    def snapshot(
        self,
        circuit: Selector | None = None,
        *,
        fields: Sequence[str] | None = None,
        detail: Literal["topology"],
        region: Region | None = None,
        kinds: Sequence[str] | None = None,
        label_contains: str | None = None,
        neighborhood: NeighborhoodQuery | None = None,
    ) -> TopologyProjectSnapshot:
        """Read terminal geometry without per-component property maps."""

    @overload
    def snapshot(
        self,
        circuit: Selector | None = None,
        *,
        fields: Sequence[str] | None = None,
        detail: Literal["summary"],
        region: Region | None = None,
        kinds: Sequence[str] | None = None,
        label_contains: str | None = None,
        neighborhood: NeighborhoodQuery | None = None,
    ) -> SummaryProjectSnapshot:
        """Read compact component records and sheet counts."""

    def snapshot(
        self,
        circuit: Selector | None = None,
        *,
        fields: Sequence[str] | None = None,
        detail: SnapshotDetail | None = None,
        region: Region | None = None,
        kinds: Sequence[str] | None = None,
        label_contains: str | None = None,
        neighborhood: NeighborhoodQuery | None = None,
    ) -> ProjectSnapshot | TopologyProjectSnapshot | SummaryProjectSnapshot:
        """Read selected definitions. Neighborhood queries require one circuit."""
        return cast(
            ProjectSnapshot | TopologyProjectSnapshot | SummaryProjectSnapshot,
            self.call(
                "project_snapshot",
                **_supplied(
                    circuit=circuit,
                    fields=fields,
                    detail=detail,
                    region=region,
                    kinds=kinds,
                    label_contains=label_contains,
                    neighborhood=neighborhood,
                ),
            ),
        )

    def library_catalog(self, kind: LibraryKind | None = None) -> LibraryCatalog:
        """Discover libraries starting in this project's directory."""
        return cast(LibraryCatalog, self.call("library_catalog", **_supplied(kind=kind)))

    def add_library(
        self,
        path: File,
        *,
        circuits: Sequence[str] | None = None,
        dry_run: bool = False,
        guard: Guard | None = None,
    ) -> LibraryAddResult:
        """Register Wasm or import public circuits by name or agent ID. Empty selects all."""
        return cast(
            LibraryAddResult,
            self.call(
                "project_library_add",
                path=path,
                dry_run=dry_run,
                **_supplied(circuits=circuits, guard=guard),
            ),
        )

    def check_library_updates(self, library_id: str | None = None) -> LibraryUpdates:
        """Compare embedded definitions and saved plugin requirements with live sources."""
        return cast(
            LibraryUpdates,
            self.call("project_library_check_updates", **_supplied(library_id=library_id)),
        )

    def update_library(
        self,
        library_id: str,
        *,
        allow_breaking: bool = False,
        dry_run: bool = False,
        guard: Guard | None = None,
    ) -> LibraryUpdateResult:
        """Pull a circuit library revision after reviewing changes to parent contacts."""
        return cast(
            LibraryUpdateResult,
            self.call(
                "project_library_update",
                library_id=library_id,
                allow_breaking=allow_breaking,
                dry_run=dry_run,
                **_supplied(guard=guard),
            ),
        )

    def detach_library(
        self,
        circuit: Selector,
        *,
        dry_run: bool = False,
        guard: Guard | None = None,
    ) -> LibraryDetachResult:
        """Make a snapshot editable and promote helpers used only by that circuit."""
        return cast(
            LibraryDetachResult,
            self.call(
                "project_library_detach",
                circuit=circuit,
                dry_run=dry_run,
                **_supplied(guard=guard),
            ),
        )

    def export_bundle(
        self,
        output: File,
        *,
        include_library_sources: bool = False,
        force: bool = False,
    ) -> BundleExportResult:
        """Bundle the live document, including unsaved edits, without changing its binding."""
        return cast(
            BundleExportResult,
            self.call(
                "project_export_bundle",
                output=output,
                include_library_sources=include_library_sources,
                force=force,
            ),
        )

    def dependencies(self) -> list[PluginDependency]:
        """Resolve the project's recorded and referenced Wasm modules without simulation."""
        result = self.call("project_snapshot", fields=["dependencies"])
        return cast(list[PluginDependency], result["dependencies"])

    def netlist(
        self,
        circuit: Selector | None = None,
        *,
        include_wires: bool = False,
        include_bits: bool = False,
        components: Sequence[Reference] | None = None,
        hops: int | None = None,
    ) -> NetlistResult:
        """Read logical nets. On one circuit, select component nets and up to four extra hops."""
        return cast(
            NetlistResult,
            self.call(
                "project_netlist",
                **_supplied(
                    circuit=circuit,
                    include_wires=include_wires or None,
                    include_bits=include_bits or None,
                    components=components,
                    hops=hops,
                ),
            ),
        )

    def metrics(
        self,
        circuit: Selector | None = None,
        *,
        labels: MetricsLabels | None = None,
        quality: bool | None = None,
        text_scope: TextScope | None = None,
        nets: NetSelection = "all",
        sort: NetSort = "wire_length",
        net_limit: int | None = None,
        net_cursor: str | None = None,
    ) -> MetricsResult:
        """Rank each sheet's nets. Continue with a circuit and its next_cursor."""
        return cast(
            MetricsResult,
            self.call(
                "project_metrics",
                nets=nets,
                sort=sort,
                **_supplied(
                    circuit=circuit,
                    labels=labels,
                    quality=quality,
                    text_scope=text_scope,
                    net_limit=net_limit,
                    net_cursor=net_cursor,
                ),
            ),
        )

    def check(
        self,
        circuit: Selector | None = None,
        *,
        detail: CheckDetail | None = None,
        scope: CheckScope = "definition",
    ) -> CheckResult:
        """Check separate definitions or trace the hierarchy rooted at circuit or main."""
        return cast(
            CheckResult,
            self.call(
                "project_check", scope=scope, **_supplied(circuit=circuit, detail=detail)
            ),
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
        show_values: bool = True,
        inspect_visuals: bool = False,
        viewport: tuple[float, float, float, float] | None = None,
        focus: RenderFocus | None = None,
        overlays: RenderOverlays | None = None,
        memory_views: Sequence[MemoryView] | None = None,
        include_simulation: bool | None = None,
        instance_path: Sequence[Selector] = (),
        force: bool = False,
    ) -> RenderResult:
        """Write the in-memory circuit or symbol to a PNG. Set force to replace a file.

        An open simulation is included by default, without advancing it. Select a
        child with instance_path. Use zoom as a factor (1.5 for 150%) and viewport
        as (x, y, width, height) in zoomed logical points. Output sizes are pixels.
        Use focus for a padded world crop instead of viewport. Set overlays to mark
        findings and selections. Both options require a circuit view. Select RAM
        windows with memory_views without changing live ports or memory.
        Set show_values=False for a simulated circuit without wire and pin values.
        Set inspect_visuals=True to inspect all circuit text at unit zoom.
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
                    show_values=None if show_values else False,
                    inspect_visuals=inspect_visuals or None,
                    viewport=viewport,
                    focus=focus,
                    overlays=overlays,
                    memory_views=memory_views,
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
        metrics_options: MetricsOptions | None = None,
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
            metrics_options=metrics_options,
        )

    def compare_plans(
        self,
        candidates: Sequence[
            tuple[str, PatchBuilder | PatchOp | Sequence[PatchOp] | None]
        ],
        *,
        metrics_options: MetricsOptions | None = None,
        guard: Guard | None = None,
    ) -> PlanComparison:
        """Rank up to 32 named proposals against one guarded, unchanged document.

        Supply None or an empty sequence to name the baseline. Otherwise the
        baseline is called current. A revision conflict aborts the comparison.
        """
        if len(candidates) > 32:
            raise ValueError("Compare at most 32 candidates.")
        options: MetricsOptions = {**(metrics_options or {})}
        if options.get("labels") == "none" or "net_cursor" in options:
            raise ValueError(
                "Comparison needs label evidence and a fresh metrics query."
            )
        options.setdefault("labels", "measured")
        options["quality"] = True
        options["text_scope"] = "static"
        queries: Guard = {**(guard or {})}
        if "revision" not in queries:
            queries["revision"] = self.snapshot(fields=["name"], detail="summary")[
                "revision"
            ]
        trials: list[PlanTrial] = []
        names: set[str] = set()
        baseline: PlanTrial | None = None
        for name, spec in candidates:
            if not name.strip() or name in names:
                raise ValueError("Each candidate needs a unique, nonblank name.")
            names.add(name)
            operations: tuple[PatchOp, ...]
            if isinstance(spec, PatchBuilder):
                operations = spec.ops
            elif isinstance(spec, Mapping):
                operations = (cast(PatchOp, spec),)
            else:
                operations = tuple(spec or ())
            trial: PlanTrial = {
                "name": name,
                "operations": operations,
                "elapsed_ms": 0.0,
            }
            if operations:
                trials.append(trial)
            elif baseline is None:
                baseline = trial
            else:
                raise ValueError("Supply only one baseline.")
        if baseline is None:
            if "current" in names:
                raise ValueError(
                    "Reserve current for the baseline or supply a named baseline."
                )
            baseline = {"name": "current", "operations": (), "elapsed_ms": 0.0}
        trials.insert(0, baseline)
        for trial in trials:
            start = perf_counter()
            operations = trial["operations"]
            try:
                for scope in ("static", "document"):
                    opts: MetricsOptions = {
                        **options,
                        "text_scope": cast(TextScope, scope),
                    }
                    reply: PlanResult | PatchResult
                    if operations and operations[-1]["op"] in _PLANNABLE:
                        planned = self.plan(
                            cast(PlanOp, operations[-1]),
                            after=operations[:-1],
                            guard=queries,
                            inspect=["check", "metrics"],
                            metrics_options=opts,
                        )
                        if scope == "static":
                            trial["proposal"] = planned["proposal"]
                        reply = planned
                    else:
                        reply = self.patch(
                            operations,
                            dry_run=True,
                            guard=queries,
                            inspect=["check", "metrics"],
                            metrics_options=opts,
                        )
                    assert "metrics" in reply and "check" in reply
                    metrics = reply["metrics"]
                    if scope == "document":
                        trial["document"] = metrics["totals"]
                    else:
                        trial["metrics"] = metrics
                        trial["totals"] = metrics["totals"]
                        trial["check"] = reply["check"]
                        trial["footprint"] = sum(
                            (box[1][0] - box[0][0]) * (box[1][1] - box[0][1])
                            for sheet in metrics["circuits"]
                            if (box := sheet["bounds"])
                        )
            except CliError as error:
                if trial is baseline or error.code == "conflict":
                    raise
                trial["failure"] = {
                    "code": error.code,
                    "message": error.message,
                    "details": error.details,
                }
            trial["elapsed_ms"] = (perf_counter() - start) * 1000
            if "failure" not in trial:
                original = _trial_values(baseline)
                trial["delta"] = {
                    key: value - before
                    if value is not None and (before := original.get(key)) is not None
                    else None
                    for key, value in _trial_values(trial).items()
                }
        trials.sort(key=_rank_trial)
        best = trials[0]
        return {
            "guard": queries,
            "baseline": baseline,
            "ranked": trials,
            "winner": best
            if "failure" not in best and "check" in best and best["check"]["ok"]
            else None,
        }

    def plan(
        self,
        op: PlanOp,
        *,
        after: PatchBuilder | Sequence[PatchOp] = (),
        guard: Guard | None = None,
        inspect: Sequence[Literal["diff", "check", "metrics", "netlist"]] | None = None,
        metrics_options: MetricsOptions | None = None,
    ) -> PlanResult:
        """Review an operation after a disposable prefix. Check session_id and replay with guard.revision set to base_revision."""
        return cast(
            PlanResult,
            self.call(
                "project_plan",
                prefix_ops=after.ops if isinstance(after, PatchBuilder) else after,
                op=op,
                **_supplied(guard=guard, inspect=inspect, metrics_options=metrics_options),
            ),
        )

    def patch(
        self,
        ops: PatchBuilder | Sequence[PatchOp],
        dry_run: bool = False,
        *,
        guard: Guard | None = None,
        inspect: Sequence[Inspection] | None = None,
        metrics_options: MetricsOptions | None = None,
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
                    metrics_options=metrics_options,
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
        if type(delta) is not int or type(self.delta) is not int:
            raise TypeError("Axis deltas must be integers.")
        return replace(self, delta=self.delta + delta)

    def __sub__(self, delta: int) -> Axis:
        """Subtract a world-space offset from this target."""
        if type(delta) is not int:
            raise TypeError("Axis deltas must be integers.")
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


def _expand_guide(fields: Mapping[str, object]) -> Mapping[str, object]:
    """Expand a reusable guide before the common owner-aware encoder freezes it."""
    if "guide" not in fields:
        return fields
    result = dict(fields)
    guide = result.pop("guide")
    if isinstance(guide, (ViaX, ViaY)):
        guide = {"trunk": guide}
    if not isinstance(guide, Mapping) or not set(guide) <= {
        "waypoints", "trunk", "route_mode", "corner"
    }:
        raise ValueError("Expected a routing guide.")
    if result.keys() & guide.keys():
        raise ValueError("Specify each guide field only once.")
    result.update(guide)
    return result


@dataclass(frozen=True)
class AgentId:
    """Persistent ID distinguished from a patch-local alias."""

    value: str


Owner: TypeAlias = Selector | AgentId


class FontFields(TypedDict, total=False):
    """Fields for font fields."""

    family: str
    size: int
    bold: bool
    italic: bool


AndValue: TypeAlias = Literal["disconnected", "direct", "inverted"]


class DocumentProperties(TypedDict, total=False):
    """Sparse built-in document fields. The component catalog determines which keys apply."""

    appearance: SplitAppearance
    bit_order: BitOrder | LedBarOrder
    lsb: int
    op: ReductionOp
    ticks: int
    digits: HexDigits
    show_dp: bool
    mode: BreakpointMode
    enabled: bool
    message: str
    dx: int
    dy: int
    elbow: CalloutElbow
    arrow: CalloutArrow
    active_high: bool
    address_bits: int
    background: Sequence[int]
    bit_inputs: int
    buffer_len: int
    color: Sequence[int] | str
    columns: int
    contents: Sequence[Sequence[int]]
    control_left: bool
    controls: str
    counter_max: int
    counter_old: bool
    counter_overflow: str
    disabled_zero: bool
    enable: bool
    fanout: int
    fill_alpha: int
    font: FontFields
    gate_bottom_right: bool
    group_bits: int
    halign: str
    height: int
    high_ticks: int
    in_width: int
    input_bits: int
    input_plane: Sequence[Sequence[AndValue]]
    inputs: int
    interface: str
    label: str
    label_facing: Facing | Literal["center"]
    low_ticks: int
    mapping: Sequence[int | None]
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
    off_color: Sequence[int]
    on_color: Sequence[int]
    out_width: int
    output: bool | str
    output_plane: Sequence[Sequence[bool]]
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
    width: int
    xor_odd: bool
    constant: int
    position: Point
    facing: Facing
    bits: int


class _LabeledProperties(TypedDict, total=False):
    """Optional label and text style."""

    label: str
    font: FontFields
    color: RGBA
    facing: Facing


class BitSliceProperties(_LabeledProperties, total=False):
    """Copy bits starting at lsb, with lsb + bits at most input_bits."""

    input_bits: int
    bits: int
    lsb: int


class ReductionGateProperties(_LabeledProperties, total=False):
    """Combine one bus into a single output bit."""

    bits: int
    op: ReductionOp


class ResetPulseProperties(_LabeledProperties, total=False):
    """Assert the reset output for 1 to 65535 ticks after reset or trigger."""

    ticks: int
    active_high: bool
    label_facing: Facing


class _DisplayColors(TypedDict, total=False):
    """RGBA channels for active, inactive and housing colors."""

    on_color: RGBA
    off_color: RGBA
    background: RGBA


class LedBarProperties(_LabeledProperties, _DisplayColors, total=False):
    """Display 2 to 32 bits in the selected order and polarity."""

    bits: int
    bit_order: LedBarOrder
    active_high: bool
    label_facing: Facing


class HexDisplayProperties(_DisplayColors, total=False):
    """Display one nibble per digit with an optional decimal point bus."""

    digits: HexDigits
    show_dp: bool


class BreakpointProperties(_LabeledProperties, total=False):
    """Observe a trigger level or compare two buses at settled boundaries."""

    mode: BreakpointMode
    bits: int
    active_high: bool
    enabled: bool
    message: str
    label_facing: Facing


class CalloutProperties(TypedDict, total=False):
    """Draw a non-electrical leader from the label to a relative endpoint."""

    dx: int
    dy: int
    elbow: CalloutElbow
    arrow: CalloutArrow
    label: str
    font: FontFields
    color: Color | str


ComponentProperties: TypeAlias = (
    DocumentProperties
    | BitSliceProperties
    | ReductionGateProperties
    | ResetPulseProperties
    | LedBarProperties
    | HexDisplayProperties
    | BreakpointProperties
    | CalloutProperties
)


class PlaProgram(TypedDict):
    """Complete replacement of both term-major planes and dimensions."""

    inputs: int
    terms: int
    outputs: int
    input_plane: Sequence[Sequence[AndValue]]
    output_plane: Sequence[Sequence[bool]]


class AndCell(TypedDict):
    """Fields for and cell."""

    plane: Literal["and"]
    row: int
    column: int
    value: AndValue


class OrCell(TypedDict):
    """Fields for or cell."""

    plane: Literal["or"]
    row: int
    column: int
    value: bool


PlaCell: TypeAlias = AndCell | OrCell

PropertyValue: TypeAlias = (
    bool
    | int
    | str
    | FontFields
    | Sequence[int | None]
    | Sequence[Sequence[int | bool | str]]
)


class _AxisOptions(TypedDict, total=False):
    """Fields for axis options."""

    delta: int
    snap: Snap
    self: str
    self_port: Selector


class FeatureAxis(_AxisOptions):
    """Fields for feature axis."""

    of: ItemSelector
    feature: str


class PortAxis(_AxisOptions):
    """Fields for port axis."""

    of: ItemSelector
    port: Selector


Coordinate: TypeAlias = int | FeatureAxis | PortAxis


class RelativePoint(TypedDict):
    """Fields for relative point."""

    x: Coordinate
    y: Coordinate


class VerticalGuide(TypedDict):
    """Fields for vertical guide."""

    x: Coordinate


class HorizontalGuide(TypedDict):
    """Fields for horizontal guide."""

    y: Coordinate


PatchPoint: TypeAlias = Point | RelativePoint

GuidePoint: TypeAlias = PatchPoint | VerticalGuide | HorizontalGuide
Waypoint: TypeAlias = GuidePoint | ViaX | ViaY | Placement
Trunk: TypeAlias = ViaX | ViaY | VerticalGuide | HorizontalGuide | Sequence[PatchPoint | Placement]


class Guide(TypedDict, total=False):
    """Fields for guide."""

    waypoints: Sequence[GuidePoint]
    trunk: VerticalGuide | HorizontalGuide | Sequence[PatchPoint]
    corner: RouteCorner
    route_mode: RouteMode


class BindingEdit(TypedDict):
    """Fields for binding edit."""

    pin: ItemSelector
    position: Point


class _Offset(TypedDict, total=False):
    """Fields for offset."""

    offset: int


class SideBinding(_Offset):
    """Fields for side binding."""

    pin: ItemSelector
    side: Facing


Binding: TypeAlias = SideBinding | BindingEdit


class SymbolLayout(TypedDict, total=False):
    """Fields for symbol layout."""

    replace_artwork: bool
    width: int
    height: int
    title: str
    fill: RGB
    stroke: RGB
    pin_labels: bool
    require_all_pins: bool
    ports: Sequence[Binding]


class DefaultInterface(TypedDict):
    """Use the native default interface without installing custom artwork."""

    kind: Literal["default"]


CutAppearance: TypeAlias = DefaultInterface | SymbolLayout


class Eligibility(TypedDict, total=False):
    """Adjust inference candidates. Only explicit groups require membership."""

    include_kinds: Sequence[str]
    exclude_kinds: Sequence[str]
    include: Sequence[Target]
    exclude: Sequence[Target]


class CutApproval(TypedDict):
    """Replay guard issued by project_plan."""

    session_id: str
    base_revision: int
    sha256: str


class _Approved(TypedDict, total=False):
    """Omitted when specifying a fresh manual cut."""

    approval: CutApproval


class TapRequest(TypedDict):
    """Fields for tap request."""

    endpoint: Endpoint
    at: PatchPoint


class WireContact(TypedDict):
    """A selected existing wire and its permitted join point."""

    wire: Target
    at: PatchPoint


ContactRequest: TypeAlias = TapRequest | WireContact


class _Contacts(TypedDict, total=False):
    """Authorizations for contacts on a checked path."""

    contacts: Sequence[ContactRequest]


class _Elbow(TypedDict, total=False):
    """Required for diagonal point pairs."""

    corner: Literal["hv", "vh"]


class _NetControls(TypedDict, total=False):
    """Fields for net controls."""

    root: Endpoint
    taps: Sequence[TapRequest]
    name_mode: Literal["automatic", "exact"]
    tap_search: TapSearch
    allow_reverse: bool
    hard_limits: HardLimits
    forbid_dangling: bool


class RouteGuide(TypedDict, total=False):
    """Reusable builder guide with raw protocol coordinates or scoped helpers."""

    waypoints: Sequence[Waypoint]
    trunk: Trunk
    route_mode: RouteMode
    corner: RouteCorner


BuilderGuide: TypeAlias = RouteGuide | Guide | ViaX | ViaY


class _NetOptions(RouteGuide, _NetControls, total=False):
    """Fields for net options."""

    guide: BuilderGuide
    style: RouteStyle
    name: str


class NetRequest(_NetOptions):
    """Fields for net request."""

    endpoints: Sequence[Endpoint]


class _BundleWire(_NetControls, total=False):
    """Wire-only controls. Waypoints guide the root to the lane."""

    style: Literal["auto", "wire"]
    waypoints: Sequence[GuidePoint]


class BundleNet(_BundleWire):
    """One bundle member with two to 64 terminals."""

    endpoints: Sequence[Endpoint]


class _BundleOptions(TypedDict, total=False):
    """Signed grid pitch defaults to 10. Direct mode forbids detours."""

    pitch: int
    mode: BundleMode
    corner: RouteCorner


class RouteBundle(_BundleOptions):
    """Ordered wire lanes at coordinate plus the lane index times pitch."""

    axis: BundleAxis
    coordinate: int
    nets: Sequence[BundleNet]


class _RouteOptions(Guide, _SinglePolicy, _RouteAvoidance, total=False):
    """Fields for route options."""

    style: RouteStyle
    explain: bool
    name: str


class _LayoutInput(_Avoidance, total=False):
    """Fields for layout input."""

    nets: Sequence[Sequence[Endpoint]]
    pinned: Sequence[Target]
    columns: Sequence[Sequence[Target]]
    keep_facing: Sequence[Target]
    origin: Point
    column_gap: int
    row_gap: int
    partial_columns: Sequence[PartialColumn]
    align: Sequence[AlignConstraint]
    distribute: Sequence[DistributeConstraint]
    lock_x: Sequence[Target]
    lock_y: Sequence[Target]
    connectivity: LayoutConnectivity
    text: LayoutText
    single_fanout: FanoutMode | SingleFanout
    wire_action: WireAction


class _GroupInput(TypedDict, total=False):
    """Fields for group input."""

    alias: str
    instance_alias: str
    position: Point
    boundaries: Sequence[BoundarySelection]


class GroupRequest(_GroupInput):
    """Fields for group request."""

    appearance: CutAppearance
    name: str
    components: Sequence[Target]


class _PluginDocument(TypedDict, total=False):
    """Fields for plugin document."""

    label: str
    facing: Facing
    font: FontFields
    color: Sequence[int]
    properties: Mapping[str, str]


class _PluginInput(_PluginDocument, total=False):
    """Fields for plugin input."""

    alias: str


class _NewComponent(TypedDict, total=False):
    """Fields for new component."""

    alias: str
    properties: ComponentProperties
    circuit_id: int
    circuit_target_alias: str
    circuit_agent_id: str


class _NewDefinition(TypedDict, total=False):
    """Fields for new definition."""

    alias: str


class _LabelInput(TypedDict, total=False):
    """Fields for label input."""

    text: str
    up: Facing
    font: FontFields
    color: RGB


class _RouteBatch(_RouteAvoidance, total=False):
    """Fields for route batch."""

    forbid_dangling: bool
    order: Literal["request", "optimized"]
    policy: RoutingOptions
    explain: bool


class _BankOptions(TypedDict, total=False):
    """Routing order and reversal permission for generated boundary nets."""

    order: Literal["request", "optimized"]
    allow_reverse: bool


class _PartitionInput(_BankOptions, total=False):
    """Fields for partition input."""

    policy: AuthoringOptions


class _OptionalOwner(TypedDict, total=False):
    """Fields for optional owner."""

    circuit: int
    circuit_alias: str
    owner_agent_id: str


class _LocalOwner(TypedDict):
    """Fields for local owner."""

    circuit: int


class _AliasOwner(TypedDict):
    """Fields for alias owner."""

    circuit_alias: str


class _PersistentOwner(TypedDict):
    """Fields for persistent owner."""

    owner_agent_id: str


_Segment = TypedDict("_Segment", {"from": PatchPoint, "to": PatchPoint})


class _AddComponent(_NewComponent):
    """Fields for add component."""

    op: Literal["add_component"]
    kind: str
    position: PatchPoint


class _AddComponentLocalOwner(_AddComponent, _LocalOwner):
    """AddComponent with LocalOwner scope."""


class _AddComponentAliasOwner(_AddComponent, _AliasOwner):
    """AddComponent with AliasOwner scope."""


class _AddComponentPersistentOwner(_AddComponent, _PersistentOwner):
    """AddComponent with PersistentOwner scope."""


AddComponentOp: TypeAlias = (
    _AddComponentLocalOwner | _AddComponentAliasOwner | _AddComponentPersistentOwner
)


class _AddSourcePlugin(_PluginInput):
    """Fields for add source plugin."""

    op: Literal["add_plugin"]
    tool: str
    position: PatchPoint
    source: PluginSource | PluginSourceInfo


class _AddSourcePluginLocalOwner(_AddSourcePlugin, _LocalOwner):
    """AddSourcePlugin with LocalOwner scope."""


class _AddSourcePluginAliasOwner(_AddSourcePlugin, _AliasOwner):
    """AddSourcePlugin with AliasOwner scope."""


class _AddSourcePluginPersistentOwner(_AddSourcePlugin, _PersistentOwner):
    """AddSourcePlugin with PersistentOwner scope."""


AddSourcePluginOp: TypeAlias = (
    _AddSourcePluginLocalOwner
    | _AddSourcePluginAliasOwner
    | _AddSourcePluginPersistentOwner
)


class _AddRecordedPlugin(_PluginInput):
    """Fields for add recorded plugin."""

    op: Literal["add_plugin"]
    tool: str
    position: PatchPoint
    plugin: str
    version: str


class _AddRecordedPluginLocalOwner(_AddRecordedPlugin, _LocalOwner):
    """AddRecordedPlugin with LocalOwner scope."""


class _AddRecordedPluginAliasOwner(_AddRecordedPlugin, _AliasOwner):
    """AddRecordedPlugin with AliasOwner scope."""


class _AddRecordedPluginPersistentOwner(_AddRecordedPlugin, _PersistentOwner):
    """AddRecordedPlugin with PersistentOwner scope."""


AddRecordedPluginOp: TypeAlias = (
    _AddRecordedPluginLocalOwner
    | _AddRecordedPluginAliasOwner
    | _AddRecordedPluginPersistentOwner
)


class _UpdatePlugin(_PluginDocument, _OptionalOwner):
    """Fields for update plugin."""

    op: Literal["update_plugin"]


class _UpdatePluginById(_UpdatePlugin, ById):
    """UpdatePlugin with ById scope."""


class _UpdatePluginByAlias(_UpdatePlugin, ByAlias):
    """UpdatePlugin with ByAlias scope."""


class _UpdatePluginByAgentId(_UpdatePlugin, ByAgentId):
    """UpdatePlugin with ByAgentId scope."""


UpdatePluginOp: TypeAlias = (
    _UpdatePluginById | _UpdatePluginByAlias | _UpdatePluginByAgentId
)


class _MoveComponent(_OptionalOwner):
    """Fields for move component."""

    op: Literal["move_component"]
    position: PatchPoint


class _MoveComponentById(_MoveComponent, ById):
    """MoveComponent with ById scope."""


class _MoveComponentByAlias(_MoveComponent, ByAlias):
    """MoveComponent with ByAlias scope."""


class _MoveComponentByAgentId(_MoveComponent, ByAgentId):
    """MoveComponent with ByAgentId scope."""


MoveComponentOp: TypeAlias = (
    _MoveComponentById | _MoveComponentByAlias | _MoveComponentByAgentId
)


class _UpdateComponent(_OptionalOwner):
    """Fields for update component."""

    op: Literal["update_component"]
    properties: ComponentProperties | PlaProgram


class _UpdateComponentById(_UpdateComponent, ById):
    """UpdateComponent with ById scope."""


class _UpdateComponentByAlias(_UpdateComponent, ByAlias):
    """UpdateComponent with ByAlias scope."""


class _UpdateComponentByAgentId(_UpdateComponent, ByAgentId):
    """UpdateComponent with ByAgentId scope."""


UpdateComponentOp: TypeAlias = (
    _UpdateComponentById | _UpdateComponentByAlias | _UpdateComponentByAgentId
)


class _RemoveComponent(_OptionalOwner):
    """Fields for remove component."""

    op: Literal["remove_component"]


class _RemoveComponentById(_RemoveComponent, ById):
    """RemoveComponent with ById scope."""


class _RemoveComponentByAlias(_RemoveComponent, ByAlias):
    """RemoveComponent with ByAlias scope."""


class _RemoveComponentByAgentId(_RemoveComponent, ByAgentId):
    """RemoveComponent with ByAgentId scope."""


RemoveComponentOp: TypeAlias = (
    _RemoveComponentById | _RemoveComponentByAlias | _RemoveComponentByAgentId
)


class _AddWire(_Segment, _Contacts):
    """Fields for add wire."""

    op: Literal["add_wire"]


class _AddWireLocalOwner(_AddWire, _LocalOwner):
    """AddWire with LocalOwner scope."""


class _AddWireAliasOwner(_AddWire, _AliasOwner):
    """AddWire with AliasOwner scope."""


class _AddWirePersistentOwner(_AddWire, _PersistentOwner):
    """AddWire with PersistentOwner scope."""


AddWireOp: TypeAlias = _AddWireLocalOwner | _AddWireAliasOwner | _AddWirePersistentOwner


class _AddRawWire(_Segment):
    """Fields for add_raw_wire."""

    op: Literal["add_raw_wire"]


class _AddRawWireLocalOwner(_AddRawWire, _LocalOwner):
    """AddRawWire with LocalOwner scope."""


class _AddRawWireAliasOwner(_AddRawWire, _AliasOwner):
    """AddRawWire with AliasOwner scope."""


class _AddRawWirePersistentOwner(_AddRawWire, _PersistentOwner):
    """AddRawWire with PersistentOwner scope."""


AddRawWireOp: TypeAlias = (
    _AddRawWireLocalOwner | _AddRawWireAliasOwner | _AddRawWirePersistentOwner
)


class _AddPolyline(_Contacts, _Elbow):
    """Fields for add_polyline."""

    op: Literal["add_polyline"]
    points: Sequence[PatchPoint]


class _AddPolylineLocalOwner(_AddPolyline, _LocalOwner):
    """AddPolyline with LocalOwner scope."""


class _AddPolylineAliasOwner(_AddPolyline, _AliasOwner):
    """AddPolyline with AliasOwner scope."""


class _AddPolylinePersistentOwner(_AddPolyline, _PersistentOwner):
    """AddPolyline with PersistentOwner scope."""


AddPolylineOp: TypeAlias = (
    _AddPolylineLocalOwner | _AddPolylineAliasOwner | _AddPolylinePersistentOwner
)


class _AddRawPolyline(_Elbow):
    """Fields for add_raw_polyline."""

    op: Literal["add_raw_polyline"]
    points: Sequence[PatchPoint]


class _AddRawPolylineLocalOwner(_AddRawPolyline, _LocalOwner):
    """AddRawPolyline with LocalOwner scope."""


class _AddRawPolylineAliasOwner(_AddRawPolyline, _AliasOwner):
    """AddRawPolyline with AliasOwner scope."""


class _AddRawPolylinePersistentOwner(_AddRawPolyline, _PersistentOwner):
    """AddRawPolyline with PersistentOwner scope."""


AddRawPolylineOp: TypeAlias = (
    _AddRawPolylineLocalOwner
    | _AddRawPolylineAliasOwner
    | _AddRawPolylinePersistentOwner
)


class _RemoveWire(_OptionalOwner):
    """Fields for remove wire."""

    op: Literal["remove_wire"]


class _RemoveWireById(_RemoveWire, ById):
    """RemoveWire with ById scope."""


class _RemoveWireByAlias(_RemoveWire, ByAlias):
    """RemoveWire with ByAlias scope."""


class _RemoveWireByAgentId(_RemoveWire, ByAgentId):
    """RemoveWire with ByAgentId scope."""


RemoveWireOp: TypeAlias = _RemoveWireById | _RemoveWireByAlias | _RemoveWireByAgentId


class _ConnectPorts(_ConnectedPorts, _RouteOptions, _NetControls):
    """Fields for connect ports."""

    op: Literal["connect_ports"]


class _ConnectPortsLocalOwner(_ConnectPorts, _LocalOwner):
    """ConnectPorts with LocalOwner scope."""


class _ConnectPortsAliasOwner(_ConnectPorts, _AliasOwner):
    """ConnectPorts with AliasOwner scope."""


class _ConnectPortsPersistentOwner(_ConnectPorts, _PersistentOwner):
    """ConnectPorts with PersistentOwner scope."""


ConnectPortsOp: TypeAlias = (
    _ConnectPortsLocalOwner | _ConnectPortsAliasOwner | _ConnectPortsPersistentOwner
)


class _ConnectNet(_RouteOptions, _NetControls):
    """Fields for connect net."""

    op: Literal["connect_net"]
    endpoints: Sequence[Endpoint]


class _ConnectNetLocalOwner(_ConnectNet, _LocalOwner):
    """ConnectNet with LocalOwner scope."""


class _ConnectNetAliasOwner(_ConnectNet, _AliasOwner):
    """ConnectNet with AliasOwner scope."""


class _ConnectNetPersistentOwner(_ConnectNet, _PersistentOwner):
    """ConnectNet with PersistentOwner scope."""


ConnectNetOp: TypeAlias = (
    _ConnectNetLocalOwner | _ConnectNetAliasOwner | _ConnectNetPersistentOwner
)


class _WithBundles(_RouteBatch, total=False):
    """Ordinary nets may be followed by additional bundles."""

    bundles: Sequence[RouteBundle]


class _RouteNets(_WithBundles):
    """Fields for route nets."""

    op: Literal["route_nets", "connect_nets"]
    nets: Sequence[NetRequest]


class _RouteNetsLocalOwner(_RouteNets, _LocalOwner):
    """RouteNets with LocalOwner scope."""


class _RouteNetsAliasOwner(_RouteNets, _AliasOwner):
    """RouteNets with AliasOwner scope."""


class _RouteNetsPersistentOwner(_RouteNets, _PersistentOwner):
    """RouteNets with PersistentOwner scope."""


class _RouteBundles(_RouteBatch):
    """Bundle-only form of the routing operation."""

    op: Literal["route_nets", "connect_nets"]
    bundles: Sequence[RouteBundle]


class _RouteBundlesLocal(_RouteBundles, _LocalOwner):
    """Route bundles by circuit ID."""


class _RouteBundlesAlias(_RouteBundles, _AliasOwner):
    """Route bundles by local alias."""


class _RouteBundlesPersistent(_RouteBundles, _PersistentOwner):
    """Route bundles by circuit agent ID."""


RouteNetsOp: TypeAlias = (
    _RouteNetsLocalOwner | _RouteNetsAliasOwner | _RouteNetsPersistentOwner
    | _RouteBundlesLocal | _RouteBundlesAlias | _RouteBundlesPersistent
)


class ComponentEndpoint(TypedDict):
    """A component selector and port on a net to edit."""

    component: int | ItemSelector
    port: Selector


class _NetSelection(TypedDict, total=False):
    """Select nets by individual terminals or all ports of components."""

    endpoints: Sequence[Endpoint | ComponentEndpoint]
    components: Sequence[Target]


class _CircuitAgentOwner(TypedDict):
    """Alternate persistent scope for synthesis and selective net edits."""

    circuit_agent_id: str


class _DisconnectOptions(_NetSelection, total=False):
    """Keep named tunnels by default."""

    remove_tunnels: bool


class _DisconnectNet(_DisconnectOptions):
    """Select at least one endpoint or component."""

    op: Literal["disconnect_net"]


class _MoveFacing(TypedDict, total=False):
    """Optional new orientation before resolving self attachments."""

    appearance: SplitAppearance
    label_facing: Facing
    top_right: bool
    branch_permutation: Sequence[int]
    facing: Facing


class RerouteMove(_MoveFacing):
    """Reposition a component and reroute all nets touching it."""

    target: Target
    position: PatchPoint


class NetOverride(_NetOptions):
    """Apply batch routing controls to one selected pre-edit net."""

    endpoint: Endpoint


class _RerouteOptions(_NetSelection, _RouteBatch, total=False):
    """Moves add every incident net to the selection."""

    moves: Sequence[RerouteMove]
    net_overrides: Sequence[NetOverride]
    replace_tunnels: bool


class _RerouteNets(_RerouteOptions):
    """Select at least one terminal, component or move."""

    op: Literal["reroute_nets"]


class _DisconnectNetLocalOwner(_DisconnectNet, _LocalOwner):
    """DisconnectNet with LocalOwner scope."""


class _DisconnectNetAliasOwner(_DisconnectNet, _AliasOwner):
    """DisconnectNet with AliasOwner scope."""


class _DisconnectNetPersistentOwner(_DisconnectNet, _PersistentOwner):
    """DisconnectNet with PersistentOwner scope."""


class _DisconnectNetCircuitAgentOwner(_DisconnectNet, _CircuitAgentOwner):
    """DisconnectNet with CircuitAgentOwner scope."""


DisconnectNetOp: TypeAlias = (
    _DisconnectNetLocalOwner
    | _DisconnectNetAliasOwner
    | _DisconnectNetPersistentOwner
    | _DisconnectNetCircuitAgentOwner
)


class _RerouteNetsLocalOwner(_RerouteNets, _LocalOwner):
    """RerouteNets with LocalOwner scope."""


class _RerouteNetsAliasOwner(_RerouteNets, _AliasOwner):
    """RerouteNets with AliasOwner scope."""


class _RerouteNetsPersistentOwner(_RerouteNets, _PersistentOwner):
    """RerouteNets with PersistentOwner scope."""


class _RerouteNetsCircuitAgentOwner(_RerouteNets, _CircuitAgentOwner):
    """RerouteNets with CircuitAgentOwner scope."""


RerouteNetsOp: TypeAlias = (
    _RerouteNetsLocalOwner
    | _RerouteNetsAliasOwner
    | _RerouteNetsPersistentOwner
    | _RerouteNetsCircuitAgentOwner
)


class _LayoutCircuit(_LayoutInput):
    """Fields for layout circuit."""

    op: Literal["layout_circuit"]


class _LayoutCircuitLocalOwner(_LayoutCircuit, _LocalOwner):
    """LayoutCircuit with LocalOwner scope."""


class _LayoutCircuitAliasOwner(_LayoutCircuit, _AliasOwner):
    """LayoutCircuit with AliasOwner scope."""


class _LayoutCircuitPersistentOwner(_LayoutCircuit, _PersistentOwner):
    """LayoutCircuit with PersistentOwner scope."""


LayoutCircuitOp: TypeAlias = (
    _LayoutCircuitLocalOwner | _LayoutCircuitAliasOwner | _LayoutCircuitPersistentOwner
)


class _SynthesisOptions(TypedDict, total=False):
    """Select gate basis, placement style and fan-in."""

    style: SynthesisStyle
    basis: SynthesisBasis
    two_input_only: bool


class _Synthesis(_SynthesisOptions):
    """Ordered interface shared by the two specification modes."""

    op: Literal["synthesize_circuit"]
    inputs: Sequence[str]
    outputs: Sequence[str]


class _TableOptions(TypedDict, total=False):
    """Select how the truth table is minimized."""

    form: SynthesisForm


class _SynthesisTable(_Synthesis, _TableOptions):
    """One truth column for every output."""

    table: SynthesisTable


class _SynthesisExpressions(_Synthesis):
    """One exact expression for every output."""

    expressions: Mapping[str, str]


class _SynthesisCreateOptions(_NewDefinition, total=False):
    """Only replacement requests can set replace to true."""

    replace: Literal[False]


class _SynthesisCreate(_SynthesisCreateOptions):
    """Create a named definition, optionally binding a batch alias."""

    name: str


class _SynthesisReplace(TypedDict):
    """Rebuild an explicitly selected definition."""

    replace: Literal[True]


class _SynthesizeTableCreate(_SynthesisTable, _SynthesisCreate):
    """Create a circuit using a truth table."""


class _SynthesizeTableLocalOwner(_SynthesisTable, _SynthesisReplace, _LocalOwner):
    """Replace a circuit by numeric ID using a truth table."""


class _SynthesizeTableAliasOwner(_SynthesisTable, _SynthesisReplace, _AliasOwner):
    """Replace a circuit by alias using a truth table."""


class _SynthesizeTablePersistentOwner(
    _SynthesisTable, _SynthesisReplace, _PersistentOwner
):
    """Replace a circuit by owner_agent_id using a truth table."""


class _SynthesizeTableCircuitAgentOwner(
    _SynthesisTable, _SynthesisReplace, _CircuitAgentOwner
):
    """Replace a circuit by circuit_agent_id using a truth table."""


class _SynthesizeExpressionsCreate(_SynthesisExpressions, _SynthesisCreate):
    """Create a circuit using expressions."""


class _SynthesizeExpressionsLocalOwner(
    _SynthesisExpressions, _SynthesisReplace, _LocalOwner
):
    """Replace a circuit by numeric ID using expressions."""


class _SynthesizeExpressionsAliasOwner(
    _SynthesisExpressions, _SynthesisReplace, _AliasOwner
):
    """Replace a circuit by alias using expressions."""


class _SynthesizeExpressionsPersistentOwner(
    _SynthesisExpressions, _SynthesisReplace, _PersistentOwner
):
    """Replace a circuit by owner_agent_id using expressions."""


class _SynthesizeExpressionsCircuitAgentOwner(
    _SynthesisExpressions, _SynthesisReplace, _CircuitAgentOwner
):
    """Replace a circuit by circuit_agent_id using expressions."""


SynthesizeCircuitOp: TypeAlias = (
    _SynthesizeTableCreate
    | _SynthesizeTableLocalOwner
    | _SynthesizeTableAliasOwner
    | _SynthesizeTablePersistentOwner
    | _SynthesizeTableCircuitAgentOwner
    | _SynthesizeExpressionsCreate
    | _SynthesizeExpressionsLocalOwner
    | _SynthesizeExpressionsAliasOwner
    | _SynthesizeExpressionsPersistentOwner
    | _SynthesizeExpressionsCircuitAgentOwner
)


class AddCircuitOp(_NewDefinition):
    """Fields for add circuit op."""

    op: Literal["add_circuit"]
    name: str


class _RenameCircuit(TypedDict):
    """Fields for rename circuit."""

    op: Literal["rename_circuit"]
    name: str


class _RenameCircuitById(_RenameCircuit, ById):
    """RenameCircuit with ById scope."""


class _RenameCircuitByAlias(_RenameCircuit, ByAlias):
    """RenameCircuit with ByAlias scope."""


class _RenameCircuitByAgentId(_RenameCircuit, ByAgentId):
    """RenameCircuit with ByAgentId scope."""


RenameCircuitOp: TypeAlias = (
    _RenameCircuitById | _RenameCircuitByAlias | _RenameCircuitByAgentId
)


class _RemoveCircuit(TypedDict):
    """Fields for remove circuit."""

    op: Literal["remove_circuit"]


class _RemoveCircuitById(_RemoveCircuit, ById):
    """RemoveCircuit with ById scope."""


class _RemoveCircuitByAlias(_RemoveCircuit, ByAlias):
    """RemoveCircuit with ByAlias scope."""


class _RemoveCircuitByAgentId(_RemoveCircuit, ByAgentId):
    """RemoveCircuit with ByAgentId scope."""


RemoveCircuitOp: TypeAlias = (
    _RemoveCircuitById | _RemoveCircuitByAlias | _RemoveCircuitByAgentId
)


class _SetMainCircuit(TypedDict):
    """Fields for set main circuit."""

    op: Literal["set_main_circuit"]


class _SetMainCircuitById(_SetMainCircuit, ById):
    """SetMainCircuit with ById scope."""


class _SetMainCircuitByAlias(_SetMainCircuit, ByAlias):
    """SetMainCircuit with ByAlias scope."""


class _SetMainCircuitByAgentId(_SetMainCircuit, ByAgentId):
    """SetMainCircuit with ByAgentId scope."""


SetMainCircuitOp: TypeAlias = (
    _SetMainCircuitById | _SetMainCircuitByAlias | _SetMainCircuitByAgentId
)


class _SetCircuitVisibility(TypedDict):
    """Visibility required for a publishing edit."""

    op: Literal["set_circuit_visibility"]
    visibility: CircuitVisibility


class _VisibilityById(_SetCircuitVisibility, _LocalOwner):
    """Select a definition by numeric circuit ID."""


class _VisibilityByAlias(_SetCircuitVisibility, _AliasOwner):
    """Select a definition by its batch alias."""


class _VisibilityByAgentId(_SetCircuitVisibility, _PersistentOwner):
    """Select a definition by its persistent agent ID."""


SetCircuitVisibilityOp: TypeAlias = (
    _VisibilityById | _VisibilityByAlias | _VisibilityByAgentId
)


class _SetCircuitLabel(_LabelInput):
    """Fields for set circuit label."""

    op: Literal["set_circuit_label"]


class _SetCircuitLabelLocalOwner(_SetCircuitLabel, _LocalOwner):
    """SetCircuitLabel with LocalOwner scope."""


class _SetCircuitLabelAliasOwner(_SetCircuitLabel, _AliasOwner):
    """SetCircuitLabel with AliasOwner scope."""


class _SetCircuitLabelPersistentOwner(_SetCircuitLabel, _PersistentOwner):
    """SetCircuitLabel with PersistentOwner scope."""


SetCircuitLabelOp: TypeAlias = (
    _SetCircuitLabelLocalOwner
    | _SetCircuitLabelAliasOwner
    | _SetCircuitLabelPersistentOwner
)


class _SetAppearance(SymbolLayout):
    """Fields for set appearance."""

    op: Literal["set_appearance"]


class _SetAppearanceLocalOwner(_SetAppearance, _LocalOwner):
    """SetAppearance with LocalOwner scope."""


class _SetAppearanceAliasOwner(_SetAppearance, _AliasOwner):
    """SetAppearance with AliasOwner scope."""


class _SetAppearancePersistentOwner(_SetAppearance, _PersistentOwner):
    """SetAppearance with PersistentOwner scope."""


class _SetAppearanceById(_SetAppearance, ById):
    """SetAppearance with ById scope."""


class _SetAppearanceByAlias(_SetAppearance, ByAlias):
    """SetAppearance with ByAlias scope."""


class _SetAppearanceByAgentId(_SetAppearance, ByAgentId):
    """SetAppearance with ByAgentId scope."""


SetAppearanceOp: TypeAlias = (
    _SetAppearanceLocalOwner
    | _SetAppearanceAliasOwner
    | _SetAppearancePersistentOwner
    | _SetAppearanceById
    | _SetAppearanceByAlias
    | _SetAppearanceByAgentId
)


class _ResetAppearance(TypedDict):
    """Fields for reset appearance."""

    op: Literal["reset_appearance"]


class _ResetAppearanceLocalOwner(_ResetAppearance, _LocalOwner):
    """ResetAppearance with LocalOwner scope."""


class _ResetAppearanceAliasOwner(_ResetAppearance, _AliasOwner):
    """ResetAppearance with AliasOwner scope."""


class _ResetAppearancePersistentOwner(_ResetAppearance, _PersistentOwner):
    """ResetAppearance with PersistentOwner scope."""


class _ResetAppearanceById(_ResetAppearance, ById):
    """ResetAppearance with ById scope."""


class _ResetAppearanceByAlias(_ResetAppearance, ByAlias):
    """ResetAppearance with ByAlias scope."""


class _ResetAppearanceByAgentId(_ResetAppearance, ByAgentId):
    """ResetAppearance with ByAgentId scope."""


ResetAppearanceOp: TypeAlias = (
    _ResetAppearanceLocalOwner
    | _ResetAppearanceAliasOwner
    | _ResetAppearancePersistentOwner
    | _ResetAppearanceById
    | _ResetAppearanceByAlias
    | _ResetAppearanceByAgentId
)


class _MaterializeDefault(TypedDict, total=False):
    """Opt in to making default styling fixed custom shapes."""

    materialize_default: bool


class _UpdateAppearance(_MaterializeDefault):
    """Fields for update appearance."""

    op: Literal["update_appearance"]
    bindings: Sequence[BindingEdit]


class _UpdateAppearanceLocalOwner(_UpdateAppearance, _LocalOwner):
    """UpdateAppearance with LocalOwner scope."""


class _UpdateAppearanceAliasOwner(_UpdateAppearance, _AliasOwner):
    """UpdateAppearance with AliasOwner scope."""


class _UpdateAppearancePersistentOwner(_UpdateAppearance, _PersistentOwner):
    """UpdateAppearance with PersistentOwner scope."""


class _UpdateAppearanceById(_UpdateAppearance, ById):
    """UpdateAppearance with ById scope."""


class _UpdateAppearanceByAlias(_UpdateAppearance, ByAlias):
    """UpdateAppearance with ByAlias scope."""


class _UpdateAppearanceByAgentId(_UpdateAppearance, ByAgentId):
    """UpdateAppearance with ByAgentId scope."""


UpdateAppearanceOp: TypeAlias = (
    _UpdateAppearanceLocalOwner
    | _UpdateAppearanceAliasOwner
    | _UpdateAppearancePersistentOwner
    | _UpdateAppearanceById
    | _UpdateAppearanceByAlias
    | _UpdateAppearanceByAgentId
)


class _ExtractSubcircuit(GroupRequest, _SinglePolicy, _BankOptions, _Approved):
    """Fields for extract subcircuit."""

    op: Literal["extract_subcircuit"]


class _ExtractSubcircuitLocalOwner(_ExtractSubcircuit, _LocalOwner):
    """ExtractSubcircuit with LocalOwner scope."""


class _ExtractSubcircuitAliasOwner(_ExtractSubcircuit, _AliasOwner):
    """ExtractSubcircuit with AliasOwner scope."""


class _ExtractSubcircuitPersistentOwner(_ExtractSubcircuit, _PersistentOwner):
    """ExtractSubcircuit with PersistentOwner scope."""


ExtractSubcircuitOp: TypeAlias = (
    _ExtractSubcircuitLocalOwner
    | _ExtractSubcircuitAliasOwner
    | _ExtractSubcircuitPersistentOwner
)


class _InferenceOptions(_PartitionInput, total=False):
    """Options exclusive to group inference."""

    name_prefix: str
    eligibility: Eligibility


class _InferPartition(_InferenceOptions):
    """Plan-only automatic grouping."""

    op: Literal["auto_partition"]
    appearance: CutAppearance


class _InferLocal(_InferPartition, _LocalOwner):
    """Infer on a numbered sheet."""


class _InferAlias(_InferPartition, _AliasOwner):
    """Infer on a batch-local sheet."""


class _InferPersistent(_InferPartition, _PersistentOwner):
    """Infer on a persistent sheet."""


InferPartitionOp: TypeAlias = _InferLocal | _InferAlias | _InferPersistent


class _AutoPartition(_PartitionInput, _Approved):
    """Fields for auto partition."""

    groups: Sequence[GroupRequest]
    op: Literal["auto_partition"]


class _AutoPartitionLocalOwner(_AutoPartition, _LocalOwner):
    """AutoPartition with LocalOwner scope."""


class _AutoPartitionAliasOwner(_AutoPartition, _AliasOwner):
    """AutoPartition with AliasOwner scope."""


class _AutoPartitionPersistentOwner(_AutoPartition, _PersistentOwner):
    """AutoPartition with PersistentOwner scope."""


AutoPartitionOp: TypeAlias = (
    _AutoPartitionLocalOwner | _AutoPartitionAliasOwner | _AutoPartitionPersistentOwner
)


class _EditPla(TypedDict):
    """Fields for edit pla."""

    op: Literal["edit_pla"]
    target: ItemSelector
    cells: Sequence[PlaCell]


class _EditPlaLocalOwner(_EditPla, _LocalOwner):
    """EditPla with LocalOwner scope."""


class _EditPlaAliasOwner(_EditPla, _AliasOwner):
    """EditPla with AliasOwner scope."""


class _EditPlaPersistentOwner(_EditPla, _PersistentOwner):
    """EditPla with PersistentOwner scope."""


EditPlaOp: TypeAlias = _EditPlaLocalOwner | _EditPlaAliasOwner | _EditPlaPersistentOwner


class _WriteRomWords(TypedDict):
    """Fields for write rom words."""

    op: Literal["write_rom"]
    target: ItemSelector
    address: int
    mode: Literal["overlay", "replace"]
    words: Sequence[int | str]


class _WriteRomWordsLocalOwner(_WriteRomWords, _LocalOwner):
    """WriteRomWords with LocalOwner scope."""


class _WriteRomWordsAliasOwner(_WriteRomWords, _AliasOwner):
    """WriteRomWords with AliasOwner scope."""


class _WriteRomWordsPersistentOwner(_WriteRomWords, _PersistentOwner):
    """WriteRomWords with PersistentOwner scope."""


WriteRomWordsOp: TypeAlias = (
    _WriteRomWordsLocalOwner | _WriteRomWordsAliasOwner | _WriteRomWordsPersistentOwner
)


class _WriteRomHex(TypedDict):
    """Fields for write rom hex."""

    op: Literal["write_rom"]
    target: ItemSelector
    address: int
    mode: Literal["overlay", "replace"]
    hex_path: File


class _WriteRomHexLocalOwner(_WriteRomHex, _LocalOwner):
    """WriteRomHex with LocalOwner scope."""


class _WriteRomHexAliasOwner(_WriteRomHex, _AliasOwner):
    """WriteRomHex with AliasOwner scope."""


class _WriteRomHexPersistentOwner(_WriteRomHex, _PersistentOwner):
    """WriteRomHex with PersistentOwner scope."""


WriteRomHexOp: TypeAlias = (
    _WriteRomHexLocalOwner | _WriteRomHexAliasOwner | _WriteRomHexPersistentOwner
)

_SharedPlan: TypeAlias = (
    LayoutCircuitOp
    | ConnectPortsOp
    | ConnectNetOp
    | RouteNetsOp
    | SynthesizeCircuitOp
    | DisconnectNetOp
    | RerouteNetsOp
    | SetAppearanceOp
    | ResetAppearanceOp
    | UpdateAppearanceOp
    | ExtractSubcircuitOp
    | AutoPartitionOp
)

PlanOp: TypeAlias = _SharedPlan | InferPartitionOp

PatchOp: TypeAlias = (
    AddComponentOp
    | AddSourcePluginOp
    | AddRecordedPluginOp
    | UpdatePluginOp
    | MoveComponentOp
    | UpdateComponentOp
    | RemoveComponentOp
    | AddPolylineOp
    | AddRawPolylineOp
    | AddRawWireOp
    | AddWireOp
    | RemoveWireOp
    | AddCircuitOp
    | RenameCircuitOp
    | RemoveCircuitOp
    | SetMainCircuitOp
    | SetCircuitVisibilityOp
    | SetCircuitLabelOp
    | EditPlaOp
    | WriteRomWordsOp
    | WriteRomHexOp
    | _SharedPlan
)


def _selector(selector: Owner) -> Target:
    if isinstance(selector, AgentId):
        return {"agent_id": selector.value}
    if type(selector) is int:
        return {"id": selector}
    if isinstance(selector, str):
        return {"alias": selector}
    raise TypeError("An ID must be an integer, alias or AgentId.")


_INTEGER_FIELDS: frozenset[str] = frozenset(
    [
        "id",
        "port",
        "circuit",
        "circuit_id",
        "position",
        "origin",
        "from",
        "to",
        "x",
        "y",
        "delta",
        "self_port",
        "bits",
        "address",
        "words",
        "row",
        "column",
        "width",
        "height",
        "fill_alpha",
        "offset",
        "pin_at",
        "symbol_at",
        "color",
        "stroke",
        "fill",
        "high_ticks",
        "low_ticks",
        "inputs",
        "outputs",
        "terms",
        "contents",
        "column_gap",
        "row_gap",
        "pitch",
        "coordinate",
        "spacing",
        "keepouts",
        "index",
        "distance",
        "offsets",
        "max_wire_length",
        "max_wire_span",
        "max_crossings",
        "max_fanout_direct",
        "max_components_per_sheet",
        "max_external_ports",
        "congestion_passes",
        "address_bits",
        "bit_inputs",
        "buffer_len",
        "counter_max",
        "fanout",
        "group_bits",
        "in_width",
        "input_bits",
        "matrix_columns",
        "matrix_persistence",
        "matrix_rows",
        "negation_mask",
        "out_width",
        "random_seed",
        "rows",
        "select_bits",
        "slider_value",
        "switch_count",
        "constant",
        "background",
        "off_color",
        "on_color",
        "size",
        "mapping",
    ]
)


def _target_fields(target: Target | Owner) -> Target:
    if isinstance(target, Mapping):
        if len(target) != 1 or not set(target) <= {"id", "agent_id", "alias"}:
            raise ValueError("Supply one id, agent_id or alias.")
        key, value = next(iter(target.items()))
        if key == "id" and type(value) is not int:
            raise TypeError("Expected an integer id.")
        if key != "id" and not isinstance(value, str):
            raise TypeError("Expected a string alias or agent_id.")
        return target
    return _selector(target)


_PLANNABLE: tuple[str, ...] = (
    "layout_circuit",
    "route_nets",
    "connect_nets",
    "connect_ports",
    "connect_net",
    "synthesize_circuit",
    "disconnect_net",
    "reroute_nets",
    "auto_partition",
    "extract_subcircuit",
    "set_appearance",
    "update_appearance",
    "reset_appearance",
)


def _trial_values(trial: PlanTrial) -> dict[str, float | None]:
    assert "totals" in trial and "document" in trial and "footprint" in trial
    values: dict[str, float | None] = {
        k: v
        for k, v in trial["totals"].items()
        if isinstance(v, (int, float)) or v is None
    }
    for key in ("wire_label_collisions", "label_overlaps"):
        values["document_" + key] = cast(int, trial["document"].get(key))
    values.update(footprint=trial["footprint"], elapsed_ms=trial["elapsed_ms"])
    return values


def _rank_trial(trial: PlanTrial) -> tuple[float, ...]:
    if "failure" in trial:
        return (2,)
    assert (
        "check" in trial
        and "totals" in trial
        and "document" in trial
        and "footprint" in trial
    )
    totals = trial["totals"]
    return (
        0 if trial["check"]["ok"] else 1,
        totals["overlapping_components"] + totals["wire_body_collisions"],
        totals["dangling_wire_ends"],
        totals["tunnels"],
        totals.get("wire_label_collisions", 0) + totals.get("label_overlaps", 0),
        trial["document"].get("wire_label_collisions", 0)
        + trial["document"].get("label_overlaps", 0),
        totals["wire_crossings"],
        totals.get("forward_backtracks", 0),
        totals.get("backtracks", 0),
        totals.get("bends", 0),
        totals.get("max_detour_ratio") or 0,
        totals["boundary_hugging_wires"],
        totals["total_wire_length"],
        trial["footprint"],
    )


class PatchBuilder:
    """Build a single atomic batch. A string owner is a batch-local alias.

    Use endpoint dictionaries such as {"alias": "a", "port": "io"}.
    The bound policy is snapshotted at construction. A per-call policy replaces
    it in full. Omitted fields use host defaults, including tunnel_policy never.
    """

    def __init__(
        self,
        owner: Owner = 1,
        *,
        policy: AuthoringPolicy | RoutingPolicy | None = None,
    ) -> None:
        """Choose the default owner (ID 1 or an alias) and optional policy for subsequent edits."""
        self._ops: list[PatchOp] = []
        _selector(owner)
        self._owner = owner
        self._aliases: set[str] = set()
        self._named_nets: dict[Owner, dict[str, _NamedNet]] = {}
        if isinstance(policy, RoutingPolicy):
            policy = AuthoringPolicy(policy)
        # Snapshot the entire binding once. Every emitted operation is then
        # recursively frozen by _encode, including any replacement mapping.
        self._policy = deepcopy(policy)

    def _alias(self) -> str:
        index = len(self._ops)
        while f"_item_{index}" in self._aliases:
            index += 1
        return f"_item_{index}"

    @property
    def ops(self) -> tuple[PatchOp, ...]:
        """Read a recursively immutable snapshot, suitable for slicing and replay."""
        return tuple(self._ops)

    def append(self, operation: PatchOp) -> PatchBuilder:
        """Append a fully specified operation without applying the builder defaults."""
        self._remember(self._encode_op(self._owner, operation))
        return self

    def pop_plan(self) -> PlanOp:
        """Remove the last operation for planning, retaining the prefix."""
        if not self._ops or self._ops[-1]["op"] not in _PLANNABLE:
            raise ValueError("Expected a plannable operation.")
        return cast(PlanOp, self._ops.pop())

    def _remember(self, op: PatchOp) -> None:
        for binding in (op, *(op.get("groups") or ())):
            for key in ("alias", "instance_alias"):
                alias = binding.get(key)
                if isinstance(alias, str):
                    self._aliases.add(alias)
        self._ops.append(op)

    def _encode_op(self, owner: Owner, operation: Mapping[str, Any]) -> PatchOp:
        op = operation["op"]
        if op in ("add_component", "update_component"):
            props = operation.get("properties")
            if props is not None and "color" in props and not isinstance(props["color"], str):
                # Normalize byte sequences. The host checks hex strings against the target kind.
                operation = {
                    **operation,
                    "properties": {**props, "color": color_rgba(props["color"])},
                }
        if op in ("connect_ports", "connect_net"):
            operation = _expand_guide(operation)
        elif op in ("route_nets", "connect_nets", "reroute_nets"):
            group = "net_overrides" if op == "reroute_nets" else "nets"
            if group in operation:
                operation = {
                    **operation,
                    group: [_expand_guide(net) for net in operation[group]],
                }
        return cast(PatchOp, self._encode(owner, operation))

    def _encode(self, owner: Owner, item: object, key: str = "") -> object:
        def axis(expr: int | Axis, name: str) -> object:
            if type(expr) is int:
                return expr
            if not isinstance(expr, Axis) or type(expr.delta) is not int:
                raise TypeError("Coordinates and deltas require integers.")
            if expr.axis != name:
                raise ValueError(f"Expected a {name} coordinate.")
            return _supplied(
                of=expr.ref,
                feature=expr.feature,
                port=expr.port,
                delta=expr.delta or None,
                self=expr.attachment,
                self_port=expr.self_port,
                snap=expr.snap,
            )

        if isinstance(item, (ComponentRef, WireRef)):
            if item.circuit._patch is not self or item.circuit.selector != owner:
                raise ValueError("Reference belongs to another owner or patch.")
            item = _selector(item.selector)
        elif isinstance(item, PortRef):
            item = {
                **cast(Target, self._encode(owner, item.component)),
                "port": item.port,
            }
        elif isinstance(item, Tap):
            item = {"endpoint": item.endpoint, "at": item.at}
        elif isinstance(item, Placement):
            item = {"x": axis(item.x, "x"), "y": axis(item.y, "y")}
        elif isinstance(item, ViaX):
            item = {"x": axis(item.x, "x")}
        elif isinstance(item, ViaY):
            item = {"y": axis(item.y, "y")}
        if isinstance(item, Mapping):
            if key == "properties" and isinstance(item.get("value"), bool):
                raise TypeError("A component value must be an integer.")
            return MappingProxyType(
                {k: self._encode(owner, v, k) for k, v in item.items()}
            )
        if isinstance(item, Sequence) and not isinstance(item, str):
            if isinstance(item, (bytes, bytearray)):
                raise TypeError("Expected a protocol sequence.")
            return tuple(self._encode(owner, v, key) for v in item)
        if isinstance(item, bool) and key in _INTEGER_FIELDS:
            raise TypeError(f"{key} requires an integer.")
        return item

    def _routing(self, op: str, fields: dict[str, object]) -> None:
        if fields.get("policy") is None and self._policy is not None:
            fields["policy"] = (
                self._policy.to_dict()
                if op == "auto_partition"
                else self._policy.routing.to_dict()
            )

    def _add(
        self, op: str, owner: Owner | None = None, **fields: object
    ) -> PatchBuilder:
        owner = self._owner if owner is None else owner
        _selector(owner)
        if op in ("rename_circuit", "remove_circuit", "set_main_circuit"):
            fields.update(_selector(owner))
        elif op != "add_circuit" and not (
            op == "synthesize_circuit" and fields.get("name") is not None
        ):
            if isinstance(owner, AgentId):
                fields["owner_agent_id"] = owner.value
            else:
                fields["circuit_alias" if isinstance(owner, str) else "circuit"] = owner
        if op in (
            "connect_ports",
            "connect_net",
            "extract_subcircuit",
            "route_nets",
            "reroute_nets",
            "auto_partition",
        ):
            self._routing(op, fields)
        if op == "route_nets" and not (fields.get("nets") or fields.get("bundles")):
            raise ValueError("Supply at least one net or bundle.")
        if op == "synthesize_circuit":
            creating = fields.get("name") is not None
            if creating == (fields.get("replace") is True):
                raise ValueError("Set replace=True only when rebuilding a circuit.")
            if (fields.get("table") is None) == (fields.get("expressions") is None):
                raise ValueError("Supply exactly one of table or expressions.")
            if fields.get("table") is None and fields.get("form") is not None:
                raise ValueError("Only truth tables accept form.")
        if op in ("disconnect_net", "reroute_nets"):
            selected = [fields.get(k) for k in ("endpoints", "components", "moves")]
            if not any(selected) or any(v is not None and not v for v in selected):
                raise ValueError("Select at least one net and omit empty lists.")
        operation = {"op": op, **_supplied(**fields)}
        self._remember(self._encode_op(owner, operation))
        return self

    @overload
    def synthesize_circuit(
        self,
        *,
        name: str,
        alias: str | None = None,
        inputs: Sequence[str],
        outputs: Sequence[str],
        table: SynthesisTable,
        form: SynthesisForm | None = None,
        basis: SynthesisBasis | None = None,
        style: SynthesisStyle | None = None,
        two_input_only: bool | None = None,
    ) -> PatchBuilder:
        """Create a definition by name or explicitly replace an owner using one specification."""

    @overload
    def synthesize_circuit(
        self,
        *,
        name: str,
        alias: str | None = None,
        inputs: Sequence[str],
        outputs: Sequence[str],
        expressions: Mapping[str, str],
        basis: SynthesisBasis | None = None,
        style: SynthesisStyle | None = None,
        two_input_only: bool | None = None,
    ) -> PatchBuilder:
        """Create a definition by name or explicitly replace an owner using one specification."""

    @overload
    def synthesize_circuit(
        self,
        *,
        owner: Owner,
        replace: Literal[True],
        inputs: Sequence[str],
        outputs: Sequence[str],
        table: SynthesisTable,
        form: SynthesisForm | None = None,
        basis: SynthesisBasis | None = None,
        style: SynthesisStyle | None = None,
        two_input_only: bool | None = None,
    ) -> PatchBuilder:
        """Create a definition by name or explicitly replace an owner using one specification."""

    @overload
    def synthesize_circuit(
        self,
        *,
        owner: Owner,
        replace: Literal[True],
        inputs: Sequence[str],
        outputs: Sequence[str],
        expressions: Mapping[str, str],
        basis: SynthesisBasis | None = None,
        style: SynthesisStyle | None = None,
        two_input_only: bool | None = None,
    ) -> PatchBuilder:
        """Create a definition by name or explicitly replace an owner using one specification."""

    def synthesize_circuit(
        self,
        *,
        name: str | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
        replace: Literal[True] | None = None,
        inputs: Sequence[str],
        outputs: Sequence[str],
        table: SynthesisTable | None = None,
        form: SynthesisForm | None = None,
        expressions: Mapping[str, str] | None = None,
        basis: SynthesisBasis | None = None,
        style: SynthesisStyle | None = None,
        two_input_only: bool | None = None,
    ) -> PatchBuilder:
        """Create a definition by name or explicitly replace an owner using one specification."""
        if (name is None) == (owner is None):
            raise ValueError("Supply a new name or one existing owner.")
        if owner is not None and alias is not None:
            raise ValueError("Only a new circuit can bind an alias.")
        return self._add(
            "synthesize_circuit",
            owner,
            name=name,
            alias=alias,
            replace=replace,
            inputs=inputs,
            outputs=outputs,
            table=table,
            expressions=expressions,
            form=form,
            basis=basis,
            style=style,
            two_input_only=two_input_only,
        )

    def add_circuit(self, name: str, alias: str | None = None) -> PatchBuilder:
        """Add a named definition. Bind alias for subsequent operations in this batch."""
        return self._add("add_circuit", name=name, alias=alias)

    def net_domain(self, owner: Owner | None = None) -> NetDomain:
        """Share the named tunnel registrations for one sheet in this patch."""
        return NetDomain(self, owner)

    def gather_bus(
        self,
        position: Point,
        *,
        width: int,
        groups: Sequence[BusGroup],
        facing: Facing = "east",
        appearance: SplitAppearance | None = None,
        bit_order: BitOrder = "ascending",
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> BusHandle:
        """Gather named, sparse bit fields. Descending reverses branch order with the names."""
        _bus_width(width)
        if (
            bit_order not in ("ascending", "descending")
            or not 1 <= len(groups) <= width
        ):
            raise ValueError("Choose a valid bit order and one to width groups.")
        if appearance is not None and appearance not in get_args(SplitAppearance):
            raise ValueError("Unknown Splitter appearance.")
        mapping: list[int | None] = [None] * width
        used: set[int] = set()
        names: dict[str, int] = {}
        count = 0
        for group in groups if bit_order == "ascending" else reversed(groups):
            if not group.ranges or type(group.discard) is not bool:
                raise ValueError(
                    "Each field needs at least one range and a boolean discard flag."
                )
            if group.name is not None:
                if (
                    group.discard
                    or not isinstance(group.name, str)
                    or not group.name.strip()
                    or group.name in names
                ):
                    raise ValueError("Use unique nonblank names on connected fields.")
                names[group.name] = count
            for lsb, size in group.ranges:
                BusSlice(lsb, size)
                if lsb + size > width:
                    raise ValueError(f"Slice exceeds the {width}-bit bus.")
                for bit in range(lsb, lsb + size):
                    if bit in used:
                        raise ValueError(f"Overlapping slices at bit {bit}.")
                    used.add(bit)
                    if not group.discard:
                        mapping[bit] = count
            if not group.discard:
                count += 1
        if not count:
            raise ValueError("At least one field must be connected.")
        sheet = CircuitBuilder(self, self._owner if owner is None else owner)
        props: DocumentProperties = {"input_bits": width, "fanout": count}
        if appearance is not None:
            props["appearance"] = appearance
        if bit_order == "descending":
            # Set the saved redistribution preference separately. Explicit
            # mapping and redistribution are mutually exclusive on one edit.
            props["bit_order"] = bit_order
        else:
            props["mapping"] = mapping
        component = sheet.add(
            "Splitter", position, facing=facing, alias=alias, props=props
        )
        if bit_order == "descending":
            sheet.update(component, {"mapping": mapping})
        branches: dict[Selector, PortRef] = {
            i: component[f"split{i}"] for i in range(count)
        }
        for name, index in names.items():
            branches[name] = branches[index]
        return BusHandle(component, component["combined"], MappingProxyType(branches))

    def split_bus(
        self,
        position: Point,
        *,
        width: int,
        slices: Sequence[BusSlice | BusGroup | tuple[int, int]],
        facing: Facing = "east",
        appearance: SplitAppearance | None = None,
        bit_order: BitOrder = "ascending",
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> BusHandle:
        """Map combined bits to named fields, leaving gaps disconnected."""
        groups = [
            item
            if isinstance(item, BusGroup)
            else BusGroup([(item.lsb, item.width)], item.name)
            if isinstance(item, BusSlice)
            else BusGroup([item])
            for item in slices
        ]
        return self.gather_bus(
            position,
            width=width,
            groups=groups,
            facing=facing,
            appearance=appearance,
            bit_order=bit_order,
            alias=alias,
            owner=owner,
        )

    def pack_bus(
        self,
        position: Point,
        *,
        width: int,
        slices: Sequence[BusSlice | BusGroup | tuple[int, int]],
        facing: Facing = "west",
        appearance: SplitAppearance | None = None,
        bit_order: BitOrder = "ascending",
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> BusHandle:
        """Place a reverse-facing Splitter using the same validated fields."""
        return self.split_bus(
            position,
            width=width,
            slices=slices,
            facing=facing,
            alias=alias,
            owner=owner,
            appearance=appearance,
            bit_order=bit_order,
        )

    def add_text(
        self,
        position: Position,
        text: str,
        *,
        color: Color | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Place a Text annotation. RGB colors default to full opacity."""
        props: DocumentProperties = {"text": text}
        if color is not None:
            props["color"] = color
        if font is not None:
            props["font"] = font
        return self.add_component(
            "Text", position, alias=alias, owner=owner, properties=props
        )

    def frame_around(
        self,
        project: Project,
        components: Sequence[ComponentRef],
        *,
        wires: Sequence[WireRef] = (),
        padding: int = 20,
        label: str | None = None,
        color: Color | str | None = None,
        fill_alpha: int | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
        labels: LabelMode = "measured",
        guard: Guard | None = None,
    ) -> ComponentRef:
        """Preview this prefix, then enclose selected ink, bodies and wire survivors on the grid."""
        if not components or type(padding) is not int or padding < 0:
            raise ValueError("Select components and use nonnegative integer padding.")
        owner = self._owner if owner is None else owner
        for ref in (*components, *wires):
            self._encode(owner, ref)
        preview = project.patch(
            self,
            dry_run=True,
            guard=guard,
            inspect=["final", "metrics"],
            metrics_options={"labels": labels, "text_scope": "static", "net_limit": 1},
        )
        index = _IdentityIndex(preview)

        def resolve(ref: ComponentRef | WireRef) -> FinalComponent:
            kind = "component" if isinstance(ref, ComponentRef) else "wire"
            key, status = index.resolve(owner, kind, ref.selector)
            if key is None:
                raise ValueError(f"Cannot frame {kind}: {status}.")
            result = index.final(key)
            if result["status"] not in ("present", "split", "merged"):
                raise ValueError(f"Cannot frame {kind}: {result['status']}.")
            return result

        points: list[list[int]] = []
        ids: set[int] = set()
        for component in components:
            part = resolve(component)
            assert "bounds" in part and "id" in part
            ids.add(part["id"])
            points.extend(part["bounds"])
        for wire in wires:
            for segment in resolve(wire).get("survivors", []):
                points.extend((segment["from"], segment["to"]))
        assert "metrics" in preview
        sheet_key, _ = index.resolve(owner, "circuit", owner)
        if sheet_key is None:
            raise ValueError("Cannot resolve the enclosing sheet.")
        tag = index.objects[sheet_key]["agent_id"]
        sheet = next(c for c in preview["metrics"]["circuits"] if c["agent_id"] == tag)
        layout = sheet["layout"]
        assert "labels" in layout
        for item in layout["labels"]["items"]:
            if item["id"] in ids:
                points.extend(item["bounds"])
        badge_width = clearance = 0
        if label:
            title = project.geometry(
                "Frame", properties=_supplied(label=label, font=font), labels=labels
            )
            for badge in title.get("captions", []):
                badge_width = max(badge_width, badge["bounds"][1][0])
                clearance = max(clearance, -badge["bounds"][0][1])
        xs, ys = zip(*points)
        left = (min(xs) - padding) // 10 * 10
        top = (min(ys) - padding - clearance) // 10 * 10
        width = max(20, max(xs) + padding - left, badge_width + padding)
        height = max(20, max(ys) + padding - top)
        if max(width, height) > 10000:
            raise ValueError("Frame exceeds the 10000-unit document limit.")
        if alias is None:
            alias = self._alias()
        self.add_frame(
            (left, top),
            width=(width + 9) // 10 * 10,
            height=(height + 9) // 10 * 10,
            label=label,
            color=color,
            fill_alpha=fill_alpha,
            font=font,
            alias=alias,
            owner=owner,
        )
        return ComponentRef(CircuitBuilder(self, owner), alias)

    def add_bit_slice(
        self,
        position: Position,
        *,
        input_bits: int = 32,
        bits: int = 8,
        lsb: int = 0,
        facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Copy a range of bits starting at the zero-based least significant bit."""
        props = _supplied(
            input_bits=input_bits,
            bits=bits,
            lsb=lsb,
            facing=facing,
            label=label,
            color=color,
            font=font,
        )
        return self.add_component(
            "Bit Slice", position, alias=alias, owner=owner, properties=cast(BitSliceProperties, props)
        )

    def add_reduction_gate(
        self,
        position: Position,
        *,
        bits: int = 8,
        op: ReductionOp = "or",
        facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Reduce a bus to a single bit using the selected operation."""
        props = _supplied(
            bits=bits,
            op=op,
            facing=facing,
            label=label,
            color=color,
            font=font,
        )
        return self.add_component(
            "Reduction Gate", position, alias=alias, owner=owner, properties=cast(ReductionGateProperties, props)
        )

    def add_reset_pulse(
        self,
        position: Position,
        *,
        ticks: int = 2,
        active_high: bool = True,
        facing: Facing | None = None,
        label_facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Place a pulse source that reloads on reset or trigger."""
        props = _supplied(
            ticks=ticks,
            active_high=active_high,
            facing=facing,
            label_facing=label_facing,
            label=label,
            color=color,
            font=font,
        )
        return self.add_component(
            "Reset Pulse", position, alias=alias, owner=owner, properties=cast(ResetPulseProperties, props)
        )

    def add_led_bar(
        self,
        position: Position,
        *,
        bits: int = 8,
        bit_order: LedBarOrder = "msb_first",
        active_high: bool = True,
        on_color: RGBA | None = None,
        off_color: RGBA | None = None,
        background: RGBA | None = None,
        facing: Facing | None = None,
        label_facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Display one light per bit, first bit at the left or top."""
        props = _supplied(
            bits=bits,
            bit_order=bit_order,
            active_high=active_high,
            on_color=on_color,
            off_color=off_color,
            background=background,
            facing=facing,
            label_facing=label_facing,
            label=label,
            color=color,
            font=font,
        )
        return self.add_component(
            "LED Bar", position, alias=alias, owner=owner, properties=cast(LedBarProperties, props)
        )

    def add_hex_display(
        self,
        position: Position,
        *,
        digits: HexDigits = 1,
        show_dp: bool | None = None,
        on_color: RGBA | None = None,
        off_color: RGBA | None = None,
        background: RGBA | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Display one to eight digits. Decimal points default on for one digit only."""
        props = _supplied(
            digits=digits,
            show_dp=show_dp,
            on_color=on_color,
            off_color=off_color,
            background=background,
        )
        return self.add_component(
            "Hex Digit Display", position, alias=alias, owner=owner, properties=cast(HexDisplayProperties, props)
        )

    def add_breakpoint(
        self,
        position: Position,
        *,
        mode: BreakpointMode = "trigger",
        bits: int = 1,
        active_high: bool = True,
        enabled: bool = True,
        message: str = "",
        facing: Facing | None = None,
        label_facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Stop on a new active trigger or an enabled inequality."""
        props = _supplied(
            mode=mode,
            bits=bits,
            active_high=active_high,
            enabled=enabled,
            message=message,
            facing=facing,
            label_facing=label_facing,
            label=label,
            color=color,
            font=font,
        )
        return self.add_component(
            "Breakpoint", position, alias=alias, owner=owner, properties=cast(BreakpointProperties, props)
        )

    def add_callout(
        self,
        position: Position,
        *,
        dx: int = 80,
        dy: int = 0,
        elbow: CalloutElbow = "straight",
        arrow: CalloutArrow = "end",
        label: str | None = None,
        color: Color | str | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Place a tail label and draw a leader to the relative endpoint."""
        props = _supplied(
            dx=dx,
            dy=dy,
            elbow=elbow,
            arrow=arrow,
            label=label,
            color=color,
            font=font,
        )
        return self.add_component(
            "Callout", position, alias=alias, owner=owner, properties=cast(CalloutProperties, props)
        )

    def add_frame(
        self,
        position: Position,
        *,
        width: int = 200,
        height: int = 140,
        label: str | None = None,
        color: Color | str | None = None,
        fill_alpha: int | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Place a Frame at its top left. Use RGB or RGBA bytes or hex and a fill_alpha byte."""
        props: DocumentProperties = {"width": width, "height": height}
        if label is not None:
            props["label"] = label
        if color is not None:
            props["color"] = color
        if fill_alpha is not None:
            props["fill_alpha"] = fill_alpha
        if font is not None:
            props["font"] = font
        return self.add_component(
            "Frame", position, alias=alias, owner=owner, properties=props
        )

    def add_component(
        self,
        kind: BuiltinKind | str,
        position: Position,
        *,
        alias: str | None = None,
        properties: ComponentProperties | None = None,
        owner: Owner | None = None,
        child: Owner | None = None,
    ) -> PatchBuilder:
        """Place a built-in with protocol properties. A Subcircuit also needs a child selector."""
        if kind.casefold() in {"hexdisplay", "hex display", "hex digit display"}:
            fields_to_check: Mapping[str, object] = properties or {}
            digits = fields_to_check.get("digits", 1)
            if type(digits) is not int or not 1 <= digits <= 8:
                raise ValueError("Hex display digits must be an integer from 1 to 8.")
            if type(fields_to_check.get("show_dp", True)) is not bool:
                raise ValueError("Hex display show_dp must be a boolean.")
        if (kind.casefold() == "subcircuit") != (child is not None):
            raise ValueError("Only a Subcircuit requires a child selector.")
        fields = {}
        if child is not None:
            _selector(child)
            if isinstance(child, AgentId):
                fields["circuit_agent_id"] = child.value
            elif isinstance(child, str):
                fields["circuit_target_alias"] = child
            else:
                fields["circuit_id"] = child
        return self._add(
            "add_component",
            owner,
            kind=kind,
            position=position,
            alias=alias,
            properties=properties,
            **fields,
        )

    def add_plugin(
        self,
        tool: str,
        position: Position,
        *,
        source: PluginSource | PluginSourceInfo | None = None,
        facing: Facing | None = None,
        font: FontFields | None = None,
        color: Sequence[int] | None = None,
        properties: Mapping[str, str] | None = None,
        alias: str | None = None,
        owner: Owner | None = None,
        label: str | None = None,
        plugin: str | None = None,
        version: str | None = None,
    ) -> PatchBuilder:
        """Place a Wasm tool by source or recorded plugin and version with string properties."""
        if (source is None and (plugin is None or version is None)) or (
            source is not None and (plugin is not None or version is not None)
        ):
            raise ValueError("Supply source or plugin and version.")
        if properties is not None and any(
            type(v) is not str for v in properties.values()
        ):
            raise TypeError("Plugin properties require strings.")
        return self._add(
            "add_plugin",
            owner,
            tool=tool,
            position=position,
            source=source,
            facing=facing,
            font=font,
            color=color,
            properties=properties,
            alias=alias,
            plugin=plugin,
            version=version,
            label=label,
        )

    def set_appearance(
        self,
        owner: Owner | None = None,
        *,
        replace_artwork: bool = False,
        require_all_pins: bool | None = None,
        width: int | None = None,
        height: int | None = None,
        title: str | None = None,
        fill: RGB | None = None,
        stroke: RGB | None = None,
        pin_labels: bool | None = None,
        ports: Sequence[Binding] | None = None,
    ) -> PatchBuilder:
        """Generate a package. Supplying ports requires every Pin unless require_all_pins is false."""
        return self._add(
            "set_appearance",
            owner,
            replace_artwork=replace_artwork,
            require_all_pins=require_all_pins,
            width=width,
            height=height,
            title=title,
            fill=fill,
            stroke=stroke,
            pin_labels=pin_labels,
            ports=ports,
        )

    def update_appearance(
        self,
        owner: Owner | None = None,
        *,
        bindings: Sequence[BindingEdit],
        materialize_default: bool = False,
    ) -> PatchBuilder:
        """Edit exact positions. Enable materialize_default to fix default styling as artwork."""
        return self._add(
            "update_appearance",
            owner,
            bindings=bindings,
            materialize_default=materialize_default,
        )

    def reset_appearance(self, owner: Owner | None = None) -> PatchBuilder:
        """Restore the default symbol while preserving parent wire coordinates."""
        return self._add("reset_appearance", owner)

    def connect_ports(
        self,
        source: Endpoint | PortRef,
        target: Endpoint | PortRef,
        *,
        owner: Owner | None = None,
        style: RouteStyle | None = None,
        name: str | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        guide: BuilderGuide | None = None,
        route_mode: RouteMode | None = None,
        root: Endpoint | None = None,
        taps: Sequence[TapRequest] | None = None,
        tap_search: TapSearch | None = None,
        allow_reverse: bool | None = None,
        name_mode: Literal["automatic", "exact"] | None = None,
        hard_limits: HardLimits | None = None,
        corner: RouteCorner | None = None,
        explain: bool | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> PatchBuilder:
        """Connect endpoint mappings or port references via waypoints or a trunk."""
        return self._add(
            "connect_ports",
            owner,
            **{"from": source, "to": target},
            avoid_labels=avoid_labels,
            label_policy=label_policy,
            quality=quality,
            forbid_unrelated_label_hits=forbid_unrelated_label_hits,
            keepouts=keepouts,
            forbid_dangling=forbid_dangling,
            root=root,
            taps=taps,
            tap_search=tap_search,
            allow_reverse=allow_reverse,
            name_mode=name_mode,
            hard_limits=hard_limits,
            style=style,
            policy=policy.to_dict() if isinstance(policy, RoutingPolicy) else policy,
            name=name,
            waypoints=waypoints,
            trunk=trunk,
            route_mode=route_mode,
            corner=corner,
            guide=guide,
            explain=explain,
        )

    def connect_net(
        self,
        endpoints: Sequence[Endpoint],
        *,
        owner: Owner | None = None,
        style: RouteStyle | None = None,
        name: str | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        guide: BuilderGuide | None = None,
        route_mode: RouteMode | None = None,
        root: Endpoint | None = None,
        taps: Sequence[TapRequest] | None = None,
        tap_search: TapSearch | None = None,
        allow_reverse: bool | None = None,
        name_mode: Literal["automatic", "exact"] | None = None,
        hard_limits: HardLimits | None = None,
        explain: bool | None = None,
        corner: RouteCorner | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> PatchBuilder:
        """Route 2–64 endpoints along an optional trunk. Waypoints require two endpoints."""
        return self._add(
            "connect_net",
            owner,
            avoid_labels=avoid_labels,
            label_policy=label_policy,
            quality=quality,
            forbid_unrelated_label_hits=forbid_unrelated_label_hits,
            keepouts=keepouts,
            forbid_dangling=forbid_dangling,
            root=root,
            taps=taps,
            tap_search=tap_search,
            allow_reverse=allow_reverse,
            name_mode=name_mode,
            hard_limits=hard_limits,
            explain=explain,
            endpoints=endpoints,
            style=style,
            policy=policy.to_dict() if isinstance(policy, RoutingPolicy) else policy,
            name=name,
            waypoints=waypoints,
            trunk=trunk,
            route_mode=route_mode,
            corner=corner,
            guide=guide,
        )

    def layout_circuit(
        self,
        owner: Owner,
        nets: Sequence[Sequence[Endpoint]] | None = None,
        *,
        columns: Sequence[Sequence[Target]] | None = None,
        keep_facing: Sequence[Target] | None = None,
        pinned: Sequence[Target] | None = None,
        origin: Point | None = None,
        column_gap: int | None = None,
        row_gap: int | None = None,
        partial_columns: Sequence[PartialColumn] | None = None,
        lock_x: Sequence[Target] | None = None,
        lock_y: Sequence[Target] | None = None,
        connectivity: LayoutConnectivity | None = None,
        text: LayoutText | None = None,
        single_fanout: FanoutMode | SingleFanout | None = None,
        wire_action: WireAction | None = None,
        avoid_labels: LabelAvoidance | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        align: Sequence[AlignConstraint] | None = None,
        distribute: Sequence[DistributeConstraint] | None = None,
    ) -> PatchBuilder:
        """Place components using explicit endpoint lists or current connectivity."""
        return self._add(
            "layout_circuit",
            owner,
            nets=nets,
            columns=columns,
            keep_facing=keep_facing,
            avoid_labels=avoid_labels,
            keepouts=keepouts,
            align=align,
            distribute=distribute,
            pinned=pinned,
            origin=origin,
            column_gap=column_gap,
            row_gap=row_gap,
            partial_columns=partial_columns,
            lock_x=lock_x,
            lock_y=lock_y,
            connectivity=connectivity,
            text=text,
            single_fanout=single_fanout,
            wire_action=wire_action,
        )

    @overload
    def disconnect_net(
        self,
        owner: Owner | None = None,
        *,
        endpoints: Sequence[Endpoint | ComponentEndpoint],
        components: Sequence[Target] | None = None,
        remove_tunnels: bool | None = None,
    ) -> PatchBuilder:
        """Remove wires on selected nets and optionally remove their tunnels."""

    @overload
    def disconnect_net(
        self,
        owner: Owner | None = None,
        *,
        endpoints: Sequence[Endpoint | ComponentEndpoint] | None = None,
        components: Sequence[Target],
        remove_tunnels: bool | None = None,
    ) -> PatchBuilder:
        """Remove wires on selected nets and optionally remove their tunnels."""

    def disconnect_net(
        self,
        owner: Owner | None = None,
        *,
        endpoints: Sequence[Endpoint | ComponentEndpoint] | None = None,
        components: Sequence[Target] | None = None,
        remove_tunnels: bool | None = None,
    ) -> PatchBuilder:
        """Remove wires on selected nets and optionally remove their tunnels."""
        return self._add(
            "disconnect_net",
            owner,
            endpoints=endpoints,
            components=components,
            remove_tunnels=remove_tunnels,
        )

    @overload
    def reroute_nets(
        self,
        owner: Owner | None = None,
        *,
        endpoints: Sequence[Endpoint | ComponentEndpoint],
        components: Sequence[Target] | None = None,
        moves: Sequence[RerouteMove] | None = None,
        net_overrides: Sequence[NetOverride] | None = None,
        replace_tunnels: bool | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> PatchBuilder:
        """Move components and reroute their nets plus any explicit selections."""

    @overload
    def reroute_nets(
        self,
        owner: Owner | None = None,
        *,
        endpoints: Sequence[Endpoint | ComponentEndpoint] | None = None,
        components: Sequence[Target],
        moves: Sequence[RerouteMove] | None = None,
        net_overrides: Sequence[NetOverride] | None = None,
        replace_tunnels: bool | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> PatchBuilder:
        """Move components and reroute their nets plus any explicit selections."""

    @overload
    def reroute_nets(
        self,
        owner: Owner | None = None,
        *,
        endpoints: Sequence[Endpoint | ComponentEndpoint] | None = None,
        components: Sequence[Target] | None = None,
        moves: Sequence[RerouteMove],
        net_overrides: Sequence[NetOverride] | None = None,
        replace_tunnels: bool | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> PatchBuilder:
        """Move components and reroute their nets plus any explicit selections."""

    def reroute_nets(
        self,
        owner: Owner | None = None,
        *,
        endpoints: Sequence[Endpoint | ComponentEndpoint] | None = None,
        components: Sequence[Target] | None = None,
        moves: Sequence[RerouteMove] | None = None,
        net_overrides: Sequence[NetOverride] | None = None,
        replace_tunnels: bool | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> PatchBuilder:
        """Move components and reroute their nets plus any explicit selections."""
        return self._add(
            "reroute_nets",
            owner,
            avoid_labels=avoid_labels,
            label_policy=label_policy,
            quality=quality,
            forbid_unrelated_label_hits=forbid_unrelated_label_hits,
            keepouts=keepouts,
            forbid_dangling=forbid_dangling,
            endpoints=endpoints,
            components=components,
            moves=moves,
            net_overrides=net_overrides,
            replace_tunnels=replace_tunnels,
            policy=policy.to_dict() if isinstance(policy, RoutingPolicy) else policy,
            order=order,
            explain=explain,
        )

    @overload
    def route_nets(
        self,
        owner: Owner,
        nets: Sequence[NetRequest],
        policy: RoutingPolicy | RoutingOptions | None = None,
        *,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        bundles: Sequence[RouteBundle] | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> PatchBuilder:
        """Route ordinary nets and optional ordered bundles together."""

    @overload
    def route_nets(
        self,
        owner: Owner,
        nets: None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        *,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        bundles: Sequence[RouteBundle],
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> PatchBuilder:
        """Route ordered bundle lanes, optionally after ordinary nets."""

    def route_nets(
        self,
        owner: Owner,
        nets: Sequence[NetRequest] | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        *,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        bundles: Sequence[RouteBundle] | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> PatchBuilder:
        """Route ordinary nets and optional ordered bundles together."""
        return self._add(
            "route_nets",
            owner,
            order=order,
            explain=explain,
            nets=nets,
            bundles=bundles,
            avoid_labels=avoid_labels,
            label_policy=label_policy,
            quality=quality,
            forbid_unrelated_label_hits=forbid_unrelated_label_hits,
            keepouts=keepouts,
            forbid_dangling=forbid_dangling,
            policy=policy.to_dict() if isinstance(policy, RoutingPolicy) else policy,
        )

    connect_nets = route_nets

    def auto_partition(
        self,
        owner: Owner,
        groups: Sequence[GroupRequest] | None = None,
        policy: AuthoringPolicy | AuthoringOptions | None = None,
        name_prefix: str | None = None,
        *,
        appearance: CutAppearance | None = None,
        eligibility: Eligibility | None = None,
        order: Literal["request", "optimized"] | None = None,
        allow_reverse: bool | None = None,
    ) -> PatchBuilder:
        """Use groups for edits. For inference supply appearance, then pop_plan and review."""
        if groups is None and appearance is None:
            raise ValueError("Inference requires an explicit appearance.")
        if groups is not None and any(
            v is not None for v in (appearance, eligibility, name_prefix)
        ):
            raise ValueError(
                "Only inference accepts appearance, eligibility or name_prefix."
            )
        return self._add(
            "auto_partition",
            owner,
            groups=groups,
            policy=policy.to_dict() if isinstance(policy, AuthoringPolicy) else policy,
            name_prefix=name_prefix,
            appearance=appearance,
            eligibility=eligibility,
            order=order,
            allow_reverse=allow_reverse,
        )

    def extract_subcircuit(
        self,
        name: str,
        components: Sequence[Target],
        *,
        alias: str | None = None,
        instance_alias: str | None = None,
        owner: Owner | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        boundaries: Sequence[BoundarySelection] | None = None,
        appearance: CutAppearance,
        position: Point | None = None,
        order: Literal["request", "optimized"] | None = None,
        allow_reverse: bool | None = None,
    ) -> PatchBuilder:
        """Move selected components to a child and reconnect the replacement instance."""
        return self._add(
            "extract_subcircuit",
            owner,
            name=name,
            components=components,
            alias=alias,
            instance_alias=instance_alias,
            boundaries=boundaries,
            appearance=appearance,
            position=position,
            policy=policy.to_dict() if isinstance(policy, RoutingPolicy) else policy,
            order=order,
            allow_reverse=allow_reverse,
        )

    def _part(
        self, ref: ComponentRef | Owner | ItemSelector, owner: Owner | None
    ) -> ItemSelector:
        if isinstance(ref, ComponentRef):
            return CircuitBuilder(
                self, self._owner if owner is None else owner
            )._target(ref)
        if isinstance(ref, Mapping):
            if len(ref) != 1 or not set(ref) <= {"id", "agent_id", "alias", "label"}:
                raise ValueError("Expected a single component selector.")
            return ref
        return _selector(ref)

    @overload
    def write_rom(
        self,
        ref: ComponentRef | Owner | ItemSelector,
        *,
        address: int,
        mode: Literal["overlay", "replace"],
        words: Sequence[int | str],
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Write words or one external image, exclusively."""

    @overload
    def write_rom(
        self,
        ref: ComponentRef | Owner | ItemSelector,
        *,
        address: int,
        mode: Literal["overlay", "replace"],
        hex_path: File,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Write words or one external image, exclusively."""

    def write_rom(
        self,
        ref: ComponentRef | Owner | ItemSelector,
        *,
        address: int,
        mode: Literal["overlay", "replace"],
        words: Sequence[int | str] | None = None,
        hex_path: File | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Write explicit words or a v2.0 raw file into document ROM."""
        if (words is None) == (hex_path is None):
            raise ValueError("Choose exactly one of words and hex_path.")
        return self._add(
            "write_rom",
            owner,
            target=self._part(ref, owner),
            address=address,
            mode=mode,
            words=words,
            hex_path=hex_path,
        )

    def edit_pla(
        self,
        ref: ComponentRef | Owner | ItemSelector,
        *,
        cells: Sequence[PlaCell],
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Change selected zero-based term and plane cells."""
        for cell in cells:
            if cell["plane"] == "or":
                if type(cell["value"]) is not bool:
                    raise TypeError("OR cells require booleans.")
            elif cell["plane"] != "and" or cell["value"] not in (
                "direct",
                "inverted",
                "disconnected",
            ):
                raise TypeError("AND cells require an input code.")
        return self._add("edit_pla", owner, target=self._part(ref, owner), cells=cells)

    def program_pla(
        self,
        ref: ComponentRef | Owner | Target,
        *,
        inputs: int,
        terms: int,
        outputs: int,
        input_plane: Sequence[Sequence[AndValue]],
        output_plane: Sequence[Sequence[bool]],
        owner: Owner | None = None,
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
            owner=owner,
            target=cast(Target, self._part(ref, owner)),
        )

    def set_circuit_visibility(
        self, visibility: CircuitVisibility, owner: Owner | None = None
    ) -> PatchBuilder:
        """Control whether a definition is exported when used as a circuit library."""
        return self._add("set_circuit_visibility", owner, visibility=visibility)

    def set_label(
        self,
        text: str | None = None,
        *,
        up: Facing | None = None,
        font: FontFields | None = None,
        color: RGB | None = None,
        owner: Owner | None = None,
    ) -> PatchBuilder:
        """Edit the definition label shown inside its instances."""
        return self._add(
            "set_circuit_label", owner, text=text, up=up, font=font, color=color
        )

    def move_component(
        self, position: Position, *, owner: Owner | None = None, target: Target | Owner
    ) -> PatchBuilder:
        """Move one selected component using host rerouting."""
        return self._add(
            "move_component", owner, position=position, **_target_fields(target)
        )

    def update_component(
        self,
        properties: ComponentProperties | PlaProgram,
        *,
        owner: Owner | None = None,
        target: Target | Owner,
    ) -> PatchBuilder:
        """Apply related properties in one operation."""
        return self._add(
            "update_component",
            owner,
            properties=dict(properties),
            **_target_fields(target),
        )

    def update_plugin(
        self,
        properties: Mapping[str, str] | None = None,
        *,
        owner: Owner | None = None,
        label: str | None = None,
        facing: Facing | None = None,
        font: FontFields | None = None,
        color: Sequence[int] | None = None,
        target: Target | Owner,
    ) -> PatchBuilder:
        """Edit raw plugin values and separate document fields."""
        if properties is not None and any(
            type(v) is not str for v in properties.values()
        ):
            raise TypeError("Plugin properties require strings.")
        return self._add(
            "update_plugin",
            owner,
            properties=properties,
            label=label,
            facing=facing,
            font=font,
            color=color,
            **_target_fields(target),
        )

    def rename_circuit(self, name: str, owner: Owner | None = None) -> PatchBuilder:
        """Rename a definition selected by ID, alias or persistent ID."""
        return self._add("rename_circuit", owner, name=name)

    def remove_circuit(self, owner: Owner | None = None) -> PatchBuilder:
        """Remove an unused definition."""
        return self._add("remove_circuit", owner)

    def set_main_circuit(self, owner: Owner | None = None) -> PatchBuilder:
        """Choose the project main definition."""
        return self._add("set_main_circuit", owner)

    def set_property(
        self,
        key: str,
        value: PropertyValue,
        *,
        owner: Owner | None = None,
        target: Target | Owner,
    ) -> PatchBuilder:
        """Target a component by id, agent_id or alias."""
        return self._add(
            "update_component", owner, properties={key: value}, **_target_fields(target)
        )

    def remove_component(
        self, *, owner: Owner | None = None, target: Target | Owner
    ) -> PatchBuilder:
        """Remove the component identified by id, agent_id or batch alias."""
        return self._add("remove_component", owner, **_target_fields(target))

    def add_wire(
        self,
        start: Position,
        end: Position,
        owner: Owner | None = None,
        *,
        contacts: Sequence[ContactRequest] | None = None,
    ) -> PatchBuilder:
        """Add a checked orthogonal segment with explicit joins."""
        return self._add(
            "add_wire", owner, contacts=contacts, **{"from": start, "to": end}
        )

    def add_raw_wire(
        self, start: Position, end: Position, owner: Owner | None = None
    ) -> PatchBuilder:
        """Add an orthogonal segment without collision checks."""
        return self._add("add_raw_wire", owner, **{"from": start, "to": end})

    def add_polyline(
        self,
        points: Sequence[Position],
        *,
        owner: Owner | None = None,
        corner: Literal["hv", "vh"] | None = None,
        contacts: Sequence[ContactRequest] | None = None,
    ) -> PatchBuilder:
        """Add an atomic checked path. Specify an elbow for diagonal pairs."""
        if not 2 <= len(points) <= 257 or corner not in (None, "hv", "vh"):
            raise ValueError(
                "Expected 2 to 257 points and an optional hv or vh corner."
            )
        return self._add(
            "add_polyline", owner, points=points, corner=corner, contacts=contacts
        )

    def add_raw_polyline(
        self,
        points: Sequence[Position],
        *,
        owner: Owner | None = None,
        corner: Literal["hv", "vh"] | None = None,
    ) -> PatchBuilder:
        """Add an atomic raw path. Specify an elbow for diagonal pairs."""
        if not 2 <= len(points) <= 257 or corner not in (None, "hv", "vh"):
            raise ValueError(
                "Expected 2 to 257 points and an optional hv or vh corner."
            )
        return self._add("add_raw_polyline", owner, points=points, corner=corner)

    def remove_wire(
        self, *, owner: Owner | None = None, target: Target | Owner
    ) -> PatchBuilder:
        """Remove a wire by id or agent_id in the chosen definition."""
        return self._add("remove_wire", owner, **_target_fields(target))


@dataclass(frozen=True)
class LayoutConfig:
    """Place logic on a 10-unit grid. Both gaps accept multiples of 10 from 20 to 1000.

    Wired sheets are protected by default. Omit nets for physical connectivity
    or supply an empty sequence for zero edges. Selectors belong to one builder.
    """

    origin: Point = (40, 40)
    column_gap: int = 100
    row_gap: int = 60
    wire_action: WireAction = "reject"
    connectivity: LayoutConnectivity | None = None
    text: LayoutText = "keep"
    single_fanout: FanoutMode | SingleFanout = "flow"
    pinned: Sequence[ComponentRef] | None = None
    columns: Sequence[Sequence[ComponentRef]] | None = None
    partial_columns: Sequence[LayoutColumn] | None = None
    lock_x: Sequence[ComponentRef] | None = None
    lock_y: Sequence[ComponentRef] | None = None
    keep_facing: Sequence[ComponentRef] | None = None
    align: Sequence[SheetAlignment | AlignConstraint] | None = None
    distribute: Sequence[SheetDistribution | DistributeConstraint] | None = None
    keepouts: Sequence[KeepoutRect] | None = None
    avoid_labels: LabelAvoidance | None = None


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

    def bind_port(
        self,
        definition: CircuitSnapshot,
        *,
        pin: Selector | None = None,
        index: int | None = None,
        direction: Literal["input", "output"],
        width: int,
    ) -> PortRef:
        """Select a child Pin by local ID, local or upstream agent ID, or interface index."""
        _bus_width(width)
        if (pin is None) == (index is None) or type(pin) not in (int, str, type(None)):
            raise ValueError("Specify exactly one Pin ID or port index.")
        ports = definition["interface_ports"]
        if isinstance(pin, str):
            origin = definition.get("library_origin")
            matches = [
                p["pin"]
                for p in definition["appearance"]["ports"]
                if p["agent_id"] == pin
                or (origin and origin["pin_map"].get(str(p["pin"])) == pin)
            ]
            if len(matches) != 1:
                raise ValueError("Expected one persistent Pin ID.")
            pin = matches[0]
        if pin is not None:
            indices = [i for i, p in enumerate(ports) if p["pin"] == pin]
            if len(indices) != 1:
                raise ValueError("Expected one local Pin ID.")
            index = indices[0]
        if type(index) is not int or not 0 <= index < len(ports):
            raise ValueError("Invalid interface port index.")
        port = ports[index]
        if port["bits"] != width or direction != (
            "output" if port["output"] else "input"
        ):
            raise ValueError("Interface width or direction mismatch.")
        return self[index]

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


def _bus_width(width: int) -> None:
    if type(width) is not int or not 1 <= width <= 32:
        raise ValueError("Bus width must be an integer from 1 to 32.")


@dataclass(frozen=True)
class BusSlice:
    """A contiguous field starting at zero-based lsb, optionally named."""

    lsb: int
    width: int
    name: str | None = None

    def __post_init__(self) -> None:
        """Reject fields outside a 32-bit word."""
        _bus_width(self.width)
        if type(self.lsb) is not int or not 0 <= self.lsb <= 32 - self.width:
            raise ValueError("Slice must lie within a 32-bit bus.")
        if self.name is not None and (not isinstance(self.name, str) or not self.name.strip()):
            raise ValueError("A slice name must be a nonblank string.")


@dataclass(frozen=True)
class BusGroup:
    """Gather non-overlapping (lsb, width) ranges in source-bit order or mark them discarded."""

    ranges: Sequence[tuple[int, int]]
    name: str | None = None
    discard: bool = False


@dataclass(frozen=True)
class BusHandle:
    """Splitter ports keyed by zero-based branch index and optional field name."""

    component: ComponentRef
    combined: PortRef
    branches: Mapping[Selector, PortRef]


class NetSummary(TypedDict):
    """Declared width, number of sinks and requested tunnel stubs."""

    width: int
    fanout: int
    tunnels: int


@dataclass
class _NamedNet:
    """The driver is always the first endpoint."""

    width: int
    endpoints: list[Endpoint]
    tunnel_name: str | None = None
    emitted: bool = False


class NetDomain:
    """Collect single-driver nets for one patch and sheet before routing."""

    def __init__(self, patch: PatchBuilder, owner: Owner | None = None) -> None:
        """Use the patch's default owner unless another sheet is selected."""
        self._patch = patch
        self._owner = patch._owner if owner is None else owner
        _selector(self._owner)
        self._nets = patch._named_nets.setdefault(self._owner, {})

    def _endpoint(self, port: PortRef | Endpoint) -> Endpoint:
        return cast(Endpoint, self._patch._encode(self._owner, port))

    def register(
        self,
        name: str,
        width: int,
        driver: PortRef | Endpoint,
        *,
        sinks: Sequence[PortRef | Endpoint] = (),
        style: Literal["wire", "tunnel"] = "tunnel",
        tunnel_name: str | None = None,
    ) -> None:
        """Register a logical key. Only tunnel requests send a label to the host."""
        _bus_width(width)
        if not name.strip() or name in self._nets or style not in ("wire", "tunnel"):
            raise ValueError(
                f"Expected a fresh nonblank logical key and valid style for {name!r}."
            )
        if style == "tunnel":
            if tunnel_name is None:
                tunnel_name = name
            if (
                not 1 <= len(tunnel_name) <= 64
                or tunnel_name != tunnel_name.strip()
                or not tunnel_name.isprintable()
                or any(n.tunnel_name == tunnel_name for n in self._nets.values())
            ):
                raise ValueError(
                    "Expected a distinct printable tunnel name of 1 to 64 characters."
                )
        elif tunnel_name is not None:
            raise ValueError("Wire groups do not take tunnel names.")
        net = _NamedNet(width, [self._endpoint(driver)], tunnel_name)
        for port in sinks:
            self._append_sink(net, port)
        self._nets[name] = net

    def _append_sink(self, net: _NamedNet, port: PortRef | Endpoint) -> None:
        endpoint = self._endpoint(port)
        if endpoint in net.endpoints or len(net.endpoints) >= 64:
            raise ValueError("Each net accepts up to 64 distinct endpoints.")
        net.endpoints.append(endpoint)

    def sink(
        self, name: str, port: PortRef | Endpoint, *, width: int | None = None
    ) -> None:
        """Add a sink before emission, optionally checking its declared width."""
        net = self._nets.get(name)
        if net is None or net.emitted:
            raise ValueError(f"Expected a registered, unrouted net named {name!r}.")
        if width is not None:
            _bus_width(width)
            if width != net.width:
                raise ValueError(f"{name!r} requires {net.width} bits, got {width}.")
        self._append_sink(net, port)

    def summary(self) -> dict[str, NetSummary]:
        """Return counts by logical key, including previously emitted nets."""
        return {
            name: {
                "width": net.width,
                "fanout": len(net.endpoints) - 1,
                "tunnels": len(net.endpoints) if net.tunnel_name is not None else 0,
            }
            for name, net in self._nets.items()
        }

    def emit(self) -> None:
        """Append a single routing request for pending nets."""
        pending = {k: v for k, v in self._nets.items() if not v.emitted}
        if not pending:
            return
        requests: list[NetRequest] = []
        for name, net in pending.items():
            if len(net.endpoints) < 2:
                raise ValueError(f"{name!r} needs at least one sink.")
            if net.tunnel_name is None:
                requests.append({"style":"wire", "endpoints":net.endpoints})
            else:
                requests.append({"style":"tunnel", "name":net.tunnel_name,
                                 "name_mode":"exact", "endpoints":net.endpoints})
        self._patch.route_nets(self._owner, requests, policy={"tunnel_policy": "explicit"})
        for net in pending.values():
            net.emitted = True


@dataclass(frozen=True)
class AppearancePort:
    """Bind a Pin by package edge or exact editable drawing position.

    Package edges use multiples of 10 from 0 to 2000. Binding edits use
    position alone on the 10-unit grid within ±1,000,000.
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
    tap_search: TapSearch | None = None
    allow_reverse: bool | None = None
    name_mode: Literal["automatic", "exact"] | None = None
    hard_limits: HardLimits | None = None
    forbid_dangling: bool | None = None
    guide: BuilderGuide | None = None


Net: TypeAlias = NetSpec | Sequence[PortRef]


class _SheetBundleWire(TypedDict, total=False):
    """Optional local controls for a single wire lane."""

    style: Literal["auto", "wire"]
    root: PortRef
    waypoints: Sequence[Waypoint]
    taps: Sequence[Tap]
    tap_search: TapSearch
    allow_reverse: Literal[False]
    hard_limits: HardLimits
    forbid_dangling: bool


class SheetBundleNet(_SheetBundleWire):
    """An ordered list of ports on one circuit builder."""

    endpoints: Sequence[PortRef]


class SheetRouteBundle(_BundleOptions):
    """Ordered local port lists, NetSpecs or member dictionaries."""

    axis: BundleAxis
    coordinate: int
    nets: Sequence[Net | SheetBundleNet]


@dataclass(frozen=True)
class Boundary:
    """Select one cut net by endpoint and optionally constrain either side."""

    endpoint: PortRef
    label: str | None = None
    pin_at: Point | None = None
    symbol_at: Point | None = None
    inside_guide: Guide | None = None
    outside_guide: Guide | None = None
    bits: int | None = None
    output: bool | None = None


@dataclass(frozen=True)
class PartitionGroup:
    """Extract disjoint components into a child. Aliases bind the definition and instance."""

    name: str
    components: Sequence[ComponentRef]
    appearance: CutAppearance
    alias: str | None = None
    instance_alias: str | None = None
    position: Point | None = None
    boundaries: Sequence[Boundary | BoundarySelection] | None = None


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
class WireTap:
    """Allow one checked join to an existing wire on this sheet."""

    wire: WireRef
    at: Position


@dataclass(frozen=True)
class PolylineHandle:
    """Half-open range of one atomic edit or several raw wire edits."""

    circuit: CircuitBuilder
    start: int
    stop: int


class _IdentityIndex:
    """Scoped lookup and directed history of a single successful submission."""

    def __init__(self, result: PatchResult) -> None:
        """Build indices once, without resolving any selector again on the host."""
        journal = result["identity"]
        self.objects = journal["objects"]
        self.changes = result["changes"]
        self._by_key: dict[tuple[str, Owner], set[int]] = {}
        self._uses: dict[int, list[IdentityUse]] = {}
        self._edges: dict[int, dict[int, list[LineageEdge]]] = {}
        self._geometry: dict[str, dict[str, object]] = {}
        for i, obj in enumerate(self.objects):
            keys: list[Owner] = [
                AgentId(obj["agent_id"]),
                *obj["local_ids"],
                *obj["aliases"],
            ]
            for key in keys:
                self._by_key.setdefault((obj["kind"], key), set()).add(i)
        for use in journal["operations"]:
            self._uses.setdefault(use["object"], []).append(use)
        for edge in journal["lineage"]:
            self._edges.setdefault(edge["from"], {}).setdefault(
                edge["step"], []
            ).append(edge)
        for sheet in result.get("final", []):
            self._geometry[sheet["agent_id"]] = {
                "id": sheet["circuit"],
                "circuit": sheet["circuit"],
                "agent_id": sheet["agent_id"],
            }
            for part in sheet["components"]:
                self._geometry[part["agent_id"]] = dict(part)
            for wire in sheet["wires"]:
                self._geometry[wire["agent_id"]] = {"circuit": sheet["circuit"], **wire}

    def resolve(
        self, owner: Owner, kind: str, key: Owner
    ) -> tuple[int | None, FinalStatus]:
        """Intersect owner and item generations before testing liveness."""
        candidates = self._by_key.get((kind, key), set())
        owners = self._by_key.get(("circuit", owner), set())
        if not candidates or not owners:
            return None, "unknown"
        scope = {self.objects[i]["agent_id"] for i in owners}
        matches = [i for i in candidates if self.objects[i]["owner_agent_id"] in scope]
        if not matches:
            return None, "wrong_scope"
        if len(matches) != 1:
            return None, "ambiguous"
        return matches[0], "present"

    def walk(self, index: int) -> tuple[set[int], set[int], FinalStatus]:
        """Apply simultaneous edges in step order, even when a split retains its own ID."""
        reached = {index}
        live = {index}
        pending = list(self._edges.get(index, {}))
        heapify(pending)
        scheduled = set(pending)
        status: FinalStatus = "present"
        while pending:
            step = heappop(pending)
            next_live = set(live)
            destinations: set[int] = set()
            for source in live:
                edges = self._edges.get(source, {}).get(step)
                if not edges:
                    continue
                next_live.discard(source)
                for edge in edges:
                    target = edge["to"]
                    if target is not None:
                        destinations.add(target)
                        reached.add(target)
                        if edge["kind"] == "move":
                            status = "moved"
                        elif edge["kind"] == "merge":
                            status = "merged"
                        elif edge["kind"] == "split":
                            status = "split"
            live = next_live | destinations
            for target in destinations:
                for later in self._edges.get(target, {}):
                    if later > step and later not in scheduled:
                        scheduled.add(later)
                        heappush(pending, later)
        present = {i for i in live if self.objects[i]["present"]}
        if not present:
            status = "removed"
        elif len(present) > 1:
            status = "split"
        return reached, present, status

    def indices(
        self, indices: set[int], roles: Sequence[IdentityRole] | None
    ) -> list[int]:
        """Collect each matching change once, in submission order."""
        return sorted(
            {
                use["op_index"]
                for i in indices
                for use in self._uses.get(i, [])
                if roles is None or use["role"] in roles
            }
        )

    def final(self, index: int) -> FinalComponent:
        """Read only geometry explicitly included by this reply."""
        _, live, status = self.walk(index)
        if not live:
            return {"status": "removed"}
        rows = [self._geometry.get(self.objects[i]["agent_id"]) for i in sorted(live)]
        if any(row is None for row in rows):
            return {"status": "not_projected"}
        if self.objects[index]["kind"] == "wire":
            return cast(FinalComponent, {"status": status, "survivors": rows})
        return cast(FinalComponent, {"status": status, **(rows[0] or {})})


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
        metrics_options: MetricsOptions | None = None,
        policy: AuthoringPolicy | RoutingPolicy | None = None,
    ) -> None:
        """Bind an unsent patch to project with optional revision guard and policy defaults."""
        self._project = project
        self._dry_run = dry_run
        self._guard = deepcopy(guard)
        self._metrics_options = deepcopy(metrics_options)
        self._inspect: list[Inspection] = list(inspect or ())
        if not dry_run and not {"diff", "final"}.intersection(self._inspect):
            self._inspect.append("final")
        self.patch = PatchBuilder(policy=policy)
        self._cache: _IdentityIndex | None = None
        self._submitted: tuple[PatchOp, ...] = ()
        self.result = None

    def __exit__(self, exc_type: object, exc: object, traceback: object) -> None:
        """Submit once on clean exit. Propagate Python and host errors to the caller."""
        if exc_type is None:
            self._submitted = self.patch.ops
            self._cache = None
            self.result = self._project.patch(
                self._submitted,
                self._dry_run,
                guard=self._guard,
                inspect=self._inspect,
                metrics_options=self._metrics_options,
            )

    def circuit_by_agent_id(self, id: str) -> CircuitBuilder:
        """Select a definition by persistent ID without a lookup."""
        return CircuitBuilder(self.patch, AgentId(id))

    def operation_for(self, error: CliError) -> PatchOp | None:
        """Return an operation only for a proven unique cause."""
        index = error.details.get("op_index")
        if (
            error.details.get("attribution") == "exact"
            and type(index) is int
            and 0 <= index < len(self._submitted)
        ):
            return self._submitted[index]
        return None

    def operations_for(self, error: CliError) -> list[PatchOp]:
        """Include both the contract owner and reported contributors, in submission order."""
        indices = [
            *error.details.get("op_indices", []),
            error.details.get("constraint_op_index"),
        ]
        if error.details.get("attribution") == "exact":
            indices.append(error.details.get("op_index"))
        return [
            self._submitted[i]
            for i in sorted(
                {i for i in indices if type(i) is int and 0 <= i < len(self._submitted)}
            )
        ]

    def _identity(self) -> _IdentityIndex:
        if self.result is None:
            raise RuntimeError("The batch has no successful result.")
        if self._cache is None:
            self._cache = _IdentityIndex(self.result)
        return self._cache

    def _resolve(
        self, ref: ComponentRef | WireRef | CircuitBuilder
    ) -> tuple[int | None, FinalStatus]:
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
        _selector(sheet.selector)
        _selector(ref.selector)
        return self._identity().resolve(sheet.selector, kind, ref.selector)

    def change(self, ref: ComponentRef | WireRef | CircuitBuilder) -> PatchChange:
        """Get the unique creation change. Existing items have no creation in this batch."""
        i, status = self._resolve(ref)
        if i is None:
            raise KeyError(status)
        index = self._identity()
        created = index.indices({i}, ["create"])
        if len(created) != 1:
            raise KeyError("No unique creation in this patch.")
        return index.changes[created[0]]

    def final(self, ref: ComponentRef | WireRef | CircuitBuilder) -> FinalComponent:
        """Resolve final geometry, wire survivors or a precise lookup status."""
        index, status = self._resolve(ref)
        return {"status": status} if index is None else self._identity().final(index)

    def changes_for(
        self,
        ref: ComponentRef | WireRef | CircuitBuilder | PolylineHandle,
        roles: Sequence[IdentityRole] | None = None,
        follow: bool = False,
    ) -> list[PatchChange]:
        """Read direct references and effects. Set follow to traverse directed lineage."""
        index = self._identity()
        if isinstance(ref, PolylineHandle):
            self._resolve(ref.circuit)
            return (
                index.changes[ref.start : ref.stop]
                if roles is None or "create" in roles
                else []
            )
        i, status = self._resolve(ref)
        if i is None:
            if status == "unknown":
                return []
            raise ValueError(status)
        reached = index.walk(i)[0] if follow else {i}
        return [index.changes[k] for k in index.indices(reached, roles)]

    def circuit(self, selector_or_alias: Selector) -> CircuitBuilder:
        """Select a numeric circuit ID or an earlier alias, e.g. batch.circuit(1)."""
        return CircuitBuilder(self.patch, selector_or_alias)

    def add_circuit(self, name: str, alias: str | None = None) -> CircuitBuilder:
        """Create a definition and return its editor. Pass it directly to add_subcircuit."""
        if alias is None:
            alias = self.patch._alias()
        self.patch.add_circuit(name, alias)
        return self.circuit(alias)


class SheetRerouteMove(_MoveFacing):
    """A sheet-local component and its new absolute or relative placement."""

    target: ComponentRef
    position: Position


class SheetNetOverride(_NetOptions):
    """Select an override by a port on this sheet."""

    endpoint: PortRef


class CircuitBuilder:
    """One definition in an atomic patch. Add components, lay out, then route the same nets."""

    selector: Owner

    def __init__(self, patch: PatchBuilder, selector: Owner) -> None:
        """Bind a low-level patch to a circuit ID or local alias. Usually use batch.circuit."""
        self._patch = patch
        _selector(selector)
        self.selector = selector

    def net_domain(self) -> NetDomain:
        """Share logical wire groups and named tunnels on this sheet."""
        return self._patch.net_domain(self.selector)

    def split_bus(
        self,
        position: Point,
        *,
        width: int,
        slices: Sequence[BusSlice | BusGroup | tuple[int, int]],
        facing: Facing = "east",
        appearance: SplitAppearance | None = None,
        bit_order: BitOrder = "ascending",
        alias: str | None = None,
    ) -> BusHandle:
        """Map combined bits to named fields, leaving gaps disconnected."""
        return self._patch.split_bus(
            position,
            width=width,
            slices=slices,
            facing=facing,
            appearance=appearance,
            bit_order=bit_order,
            alias=alias,
            owner=self.selector,
        )

    def pack_bus(
        self,
        position: Point,
        *,
        width: int,
        slices: Sequence[BusSlice | BusGroup | tuple[int, int]],
        facing: Facing = "west",
        appearance: SplitAppearance | None = None,
        bit_order: BitOrder = "ascending",
        alias: str | None = None,
    ) -> BusHandle:
        """Place a reverse-facing Splitter using the same validated fields."""
        return self._patch.pack_bus(
            position,
            width=width,
            slices=slices,
            facing=facing,
            appearance=appearance,
            bit_order=bit_order,
            alias=alias,
            owner=self.selector,
        )

    def gather_bus(
        self,
        position: Point,
        *,
        width: int,
        groups: Sequence[BusGroup],
        facing: Facing = "east",
        appearance: SplitAppearance | None = None,
        bit_order: BitOrder = "ascending",
        alias: str | None = None,
    ) -> BusHandle:
        """Gather named, sparse bit fields. Descending reverses branch order with the names."""
        return self._patch.gather_bus(
            position,
            width=width,
            groups=groups,
            facing=facing,
            appearance=appearance,
            bit_order=bit_order,
            alias=alias,
            owner=self.selector,
        )

    def frame_around(
        self,
        project: Project,
        components: Sequence[ComponentRef],
        *,
        wires: Sequence[WireRef] = (),
        padding: int = 20,
        label: str | None = None,
        color: Color | str | None = None,
        fill_alpha: int | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
        labels: LabelMode = "measured",
        guard: Guard | None = None,
    ) -> ComponentRef:
        """Preview this prefix, then enclose selected ink, bodies and wire survivors on the grid."""
        return self._patch.frame_around(
            project,
            components,
            wires=wires,
            padding=padding,
            label=label,
            color=color,
            fill_alpha=fill_alpha,
            font=font,
            alias=alias,
            owner=self.selector,
            labels=labels,
            guard=guard,
        )

    def add_bit_slice(
        self,
        position: Position,
        *,
        input_bits: int = 32,
        bits: int = 8,
        lsb: int = 0,
        facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Copy a range of bits starting at the zero-based least significant bit."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_bit_slice(
            position,
            input_bits=input_bits,
            bits=bits,
            lsb=lsb,
            facing=facing,
            label=label,
            color=color,
            font=font,
            alias=alias,
            owner=self.selector,
        )
        return ComponentRef(self, alias)

    def add_reduction_gate(
        self,
        position: Position,
        *,
        bits: int = 8,
        op: ReductionOp = "or",
        facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Reduce a bus to a single bit using the selected operation."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_reduction_gate(
            position,
            bits=bits,
            op=op,
            facing=facing,
            label=label,
            color=color,
            font=font,
            alias=alias,
            owner=self.selector,
        )
        return ComponentRef(self, alias)

    def add_reset_pulse(
        self,
        position: Position,
        *,
        ticks: int = 2,
        active_high: bool = True,
        facing: Facing | None = None,
        label_facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Place a pulse source that reloads on reset or trigger."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_reset_pulse(
            position,
            ticks=ticks,
            active_high=active_high,
            facing=facing,
            label_facing=label_facing,
            label=label,
            color=color,
            font=font,
            alias=alias,
            owner=self.selector,
        )
        return ComponentRef(self, alias)

    def add_led_bar(
        self,
        position: Position,
        *,
        bits: int = 8,
        bit_order: LedBarOrder = "msb_first",
        active_high: bool = True,
        on_color: RGBA | None = None,
        off_color: RGBA | None = None,
        background: RGBA | None = None,
        facing: Facing | None = None,
        label_facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Display one light per bit, first bit at the left or top."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_led_bar(
            position,
            bits=bits,
            bit_order=bit_order,
            active_high=active_high,
            on_color=on_color,
            off_color=off_color,
            background=background,
            facing=facing,
            label_facing=label_facing,
            label=label,
            color=color,
            font=font,
            alias=alias,
            owner=self.selector,
        )
        return ComponentRef(self, alias)

    def add_hex_display(
        self,
        position: Position,
        *,
        digits: HexDigits = 1,
        show_dp: bool | None = None,
        on_color: RGBA | None = None,
        off_color: RGBA | None = None,
        background: RGBA | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Display one to eight digits. Decimal points default on for one digit only."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_hex_display(
            position,
            digits=digits,
            show_dp=show_dp,
            on_color=on_color,
            off_color=off_color,
            background=background,
            alias=alias,
            owner=self.selector,
        )
        return ComponentRef(self, alias)

    def add_breakpoint(
        self,
        position: Position,
        *,
        mode: BreakpointMode = "trigger",
        bits: int = 1,
        active_high: bool = True,
        enabled: bool = True,
        message: str = "",
        facing: Facing | None = None,
        label_facing: Facing | None = None,
        label: str | None = None,
        color: RGBA | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Stop on a new active trigger or an enabled inequality."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_breakpoint(
            position,
            mode=mode,
            bits=bits,
            active_high=active_high,
            enabled=enabled,
            message=message,
            facing=facing,
            label_facing=label_facing,
            label=label,
            color=color,
            font=font,
            alias=alias,
            owner=self.selector,
        )
        return ComponentRef(self, alias)

    def add_callout(
        self,
        position: Position,
        *,
        dx: int = 80,
        dy: int = 0,
        elbow: CalloutElbow = "straight",
        arrow: CalloutArrow = "end",
        label: str | None = None,
        color: Color | str | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Place a tail label and draw a leader to the relative endpoint."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_callout(
            position,
            dx=dx,
            dy=dy,
            elbow=elbow,
            arrow=arrow,
            label=label,
            color=color,
            font=font,
            alias=alias,
            owner=self.selector,
        )
        return ComponentRef(self, alias)

    def add_frame(
        self,
        position: Position,
        *,
        width: int = 200,
        height: int = 140,
        label: str | None = None,
        color: Color | str | None = None,
        fill_alpha: int | None = None,
        font: FontFields | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Place a Frame at its top left. Use RGB or RGBA bytes or hex and a fill_alpha byte."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_frame(
            position,
            width=width,
            height=height,
            label=label,
            color=color,
            fill_alpha=fill_alpha,
            font=font,
            alias=alias,
            owner=self.selector,
        )
        return ComponentRef(self, alias)

    @overload
    def synthesize(
        self,
        *,
        replace: Literal[True],
        inputs: Sequence[str],
        outputs: Sequence[str],
        table: SynthesisTable,
        form: SynthesisForm | None = None,
        basis: SynthesisBasis | None = None,
        style: SynthesisStyle | None = None,
        two_input_only: bool | None = None,
    ) -> None:
        """Rebuild this sheet, retaining compatible Pin identities."""

    @overload
    def synthesize(
        self,
        *,
        replace: Literal[True],
        inputs: Sequence[str],
        outputs: Sequence[str],
        expressions: Mapping[str, str],
        basis: SynthesisBasis | None = None,
        style: SynthesisStyle | None = None,
        two_input_only: bool | None = None,
    ) -> None:
        """Rebuild this sheet, retaining compatible Pin identities."""

    def synthesize(
        self,
        *,
        replace: Literal[True],
        inputs: Sequence[str],
        outputs: Sequence[str],
        table: SynthesisTable | None = None,
        form: SynthesisForm | None = None,
        expressions: Mapping[str, str] | None = None,
        basis: SynthesisBasis | None = None,
        style: SynthesisStyle | None = None,
        two_input_only: bool | None = None,
    ) -> None:
        """Rebuild this sheet, retaining compatible Pin identities."""
        self._patch._add(
            "synthesize_circuit",
            self.selector,
            replace=replace,
            inputs=inputs,
            outputs=outputs,
            table=table,
            expressions=expressions,
            form=form,
            basis=basis,
            style=style,
            two_input_only=two_input_only,
        )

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

    def _target(self, ref: ComponentRef | WireRef) -> Target:
        return cast(Target, self._patch._encode(self.selector, ref))

    def _endpoint(self, ref: PortRef) -> Endpoint:
        return cast(Endpoint, self._patch._encode(self.selector, ref))

    def _endpoints(self, net: Net) -> list[Endpoint]:
        return [
            self._endpoint(port)
            for port in (net.endpoints if isinstance(net, NetSpec) else net)
        ]

    def _add(
        self,
        kind: str,
        at: Position,
        alias: str | None,
        properties: ComponentProperties,
        child: Owner | None = None,
    ) -> ComponentRef:
        if alias is None:
            alias = self._patch._alias()
        self._patch.add_component(
            kind,
            at,
            alias=alias,
            owner=self.selector,
            properties=properties,
            child=child,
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
        props: ComponentProperties | None = None,
        properties: ComponentProperties | None = None,
        alias: str | None = None,
    ) -> ComponentRef:
        """Place a component within ±1000000. Supply properties or props. Explicit keywords win.

        Use add("Pin", (40, 40), bits=8, label="A"). The host validates kind-specific
        properties, including widths (usually 1–32) and Constant values.
        """
        if props is not None and properties is not None:
            raise ValueError("Supply either props or properties.")
        fields = dict(properties or props or {})
        fields.update(
            _supplied(label=label, bits=bits, facing=facing, output=output, value=value)
        )
        return self._add(kind, at, alias, cast(ComponentProperties, fields))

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
        return self._add(
            "Subcircuit",
            at,
            alias,
            cast(DocumentProperties, _supplied(label=label, facing=facing)),
            target,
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
        font: FontFields | None = None,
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
            owner=self.selector,
            label=label,
            properties=dict(props or {}),
            facing=facing,
            font=font,
            color=color,
            version=version,
            plugin=plugin if isinstance(plugin, str) else None,
            source=None if isinstance(plugin, str) else plugin,
        )
        return self.component(alias)

    @overload
    def write_rom(
        self,
        ref: ComponentRef,
        *,
        address: int,
        mode: Literal["overlay", "replace"],
        words: Sequence[int | str],
    ) -> None:
        """Write words or one external image, exclusively."""

    @overload
    def write_rom(
        self,
        ref: ComponentRef,
        *,
        address: int,
        mode: Literal["overlay", "replace"],
        hex_path: File,
    ) -> None:
        """Write words or one external image, exclusively."""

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
        if words is not None and hex_path is None:
            self._patch.write_rom(
                ref, address=address, mode=mode, words=words, owner=self.selector
            )
        elif hex_path is not None and words is None:
            self._patch.write_rom(
                ref, address=address, mode=mode, hex_path=hex_path, owner=self.selector
            )
        else:
            raise ValueError("Choose exactly one of words and hex_path.")

    def edit_pla(self, ref: ComponentRef, *, cells: Sequence[PlaCell]) -> None:
        """Edit individual input or output cells, indexed from zero."""
        self._patch.edit_pla(ref, cells=cells, owner=self.selector)

    def program_pla(
        self,
        ref: ComponentRef,
        *,
        inputs: int,
        terms: int,
        outputs: int,
        input_plane: Sequence[Sequence[AndValue]],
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
            owner=self.selector,
        )

    def set_visibility(self, visibility: CircuitVisibility) -> None:
        """Publish this definition or keep it private as a helper."""
        self._patch.set_circuit_visibility(visibility, self.selector)

    def set_label(
        self,
        text: str | None = None,
        *,
        up: Facing | None = None,
        font: FontFields | None = None,
        color: RGB | None = None,
    ) -> None:
        """Change the circuit label, preserving omitted style fields."""
        self._patch.set_label(text, up=up, font=font, color=color, owner=self.selector)

    def move(self, ref: ComponentRef, at: Position) -> None:
        """Move a component and let the host reroute surviving connections."""
        self._patch.move_component(at, owner=self.selector, target=self._target(ref))

    def update(self, ref: ComponentRef, props: ComponentProperties | PlaProgram) -> None:
        """Update a group of component properties together."""
        self._patch.update_component(
            props, owner=self.selector, target=self._target(ref)
        )

    def update_plugin(
        self,
        ref: ComponentRef,
        *,
        props: Mapping[str, str] | None = None,
        label: str | None = None,
        facing: Facing | None = None,
        font: FontFields | None = None,
        color: Sequence[int] | None = None,
    ) -> None:
        """Update plugin properties or document styling."""
        self._patch.update_plugin(
            props,
            owner=self.selector,
            label=label,
            facing=facing,
            font=font,
            color=color,
            target=self._target(ref),
        )

    def remove(self, ref: ComponentRef) -> None:
        """Remove one selected component."""
        self._patch.remove_component(owner=self.selector, target=self._target(ref))

    def remove_wire(self, wire: WireRef | int) -> None:
        """Remove a wire by a scoped reference or numeric ID."""
        ref = self.wire(id=wire) if isinstance(wire, int) else wire
        self._patch.remove_wire(owner=self.selector, target=self._target(ref))

    def reset_appearance(self) -> None:
        """Restore the default symbol without moving parent wires."""
        self._patch.reset_appearance(self.selector)

    def _boundaries(
        self, choices: Sequence[Boundary | BoundarySelection] | None
    ) -> list[BoundarySelection] | None:
        if choices is None:
            return None
        result: list[dict[str, object]] = []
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
                result.append(dict(b))
        return cast(list[BoundarySelection], result)

    def extract(
        self,
        name: str,
        refs: Sequence[ComponentRef],
        *,
        alias: str | None = None,
        instance_alias: str | None = None,
        boundaries: Sequence[Boundary | BoundarySelection] | None = None,
        appearance: CutAppearance,
        position: Point | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        order: Literal["request", "optimized"] | None = None,
        allow_reverse: bool | None = None,
    ) -> CircuitBuilder:
        """Extract the selection and return its new definition for subsequent edits."""
        if alias is None:
            alias = self._patch._alias()
        self._patch.extract_subcircuit(
            name,
            [self._target(ref) for ref in refs],
            owner=self.selector,
            alias=alias,
            instance_alias=instance_alias,
            boundaries=self._boundaries(boundaries),
            appearance=appearance,
            position=position,
            policy=policy,
            order=order,
            allow_reverse=allow_reverse,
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

    def _contacts(
        self, contacts: Sequence[Tap | WireTap | ContactRequest] | None
    ) -> list[ContactRequest] | None:
        if contacts is None:
            return None
        return [
            cast(
                ContactRequest,
                self._patch._encode(
                    self.selector,
                    {"wire": c.wire, "at": c.at}
                    if isinstance(c, WireTap)
                    else {"endpoint": c.endpoint, "at": c.at}
                    if isinstance(c, Tap)
                    else c,
                ),
            )
            for c in contacts
        ]

    def add_wire(
        self,
        start: Position,
        end: Position,
        *,
        contacts: Sequence[Tap | WireTap | ContactRequest] | None = None,
    ) -> None:
        """Add one checked wire and authorize only the given contacts."""
        self._patch.add_wire(
            start, end, owner=self.selector, contacts=self._contacts(contacts)
        )

    def add_raw_wire(self, start: Position, end: Position) -> None:
        """Add one raw wire without collision checks."""
        self._patch.add_raw_wire(start, end, owner=self.selector)

    def add_polyline(
        self,
        points: Sequence[Position],
        *,
        corner: Literal["hv", "vh"] | None = None,
        contacts: Sequence[Tap | WireTap | ContactRequest] | None = None,
    ) -> PolylineHandle:
        """Add one checked polyline with explicit elbows and contacts."""
        start = len(self._patch.ops)
        self._patch.add_polyline(
            points,
            owner=self.selector,
            corner=corner,
            contacts=self._contacts(contacts),
        )
        return PolylineHandle(self, start, start + 1)

    def add_raw_polyline(
        self,
        points: Sequence[Point],
        *,
        corner: Literal["hv", "vh"] | None = None,
        split: bool = False,
    ) -> PolylineHandle:
        """Bypass collisions. Set split to emit a range of individual raw wire operations."""
        start = len(self._patch.ops)
        if not split:
            self._patch.add_raw_polyline(points, owner=self.selector, corner=corner)
        else:
            if not 2 <= len(points) <= 257 or corner not in (None, "hv", "vh"):
                raise ValueError(
                    "Expected 2 to 257 points and an optional hv or vh corner."
                )
            segments: list[tuple[Point, Point]] = []
            for (x, y), (u, v) in pairwise(points):
                if (x, y) == (u, v):
                    raise ValueError("Repeated point.")
                if x == u or y == v:
                    segments.append(((x, y), (u, v)))
                else:
                    if not corner:
                        raise ValueError("Diagonal pairs require a corner.")
                    elbow = (u, y) if corner == "hv" else (x, v)
                    segments.extend([((x, y), elbow), (elbow, (u, v))])
            if len(segments) > 256:
                raise ValueError("Too many segments.")
            for a, b in segments:
                self.add_raw_wire(a, b)
        return PolylineHandle(self, start, len(self._patch.ops))

    def connect(
        self,
        src: PortRef,
        dst: PortRef,
        *,
        style: RouteStyle = "auto",
        name: str | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        guide: BuilderGuide | None = None,
        route_mode: RouteMode | None = None,
        root: PortRef | None = None,
        taps: Sequence[Tap] | None = None,
        tap_search: TapSearch | None = None,
        allow_reverse: bool | None = None,
        name_mode: Literal["automatic", "exact"] | None = None,
        hard_limits: HardLimits | None = None,
        explain: bool | None = None,
        corner: RouteCorner | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> None:
        """Connect two ports through up to 32 waypoints or along a shared trunk.

        Guided routing can detour and favors the specified initial axis per leg.
        Direct routing enforces hv or vh. Auto prefers clear outlines and outward port exits.
        """
        self._patch.connect_ports(
            self._endpoint(src),
            self._endpoint(dst),
            owner=self.selector,
            avoid_labels=avoid_labels,
            label_policy=label_policy,
            quality=quality,
            forbid_unrelated_label_hits=forbid_unrelated_label_hits,
            keepouts=keepouts,
            forbid_dangling=forbid_dangling,
            root=self._endpoint(root) if root else None,
            taps=self._taps(taps),
            tap_search=tap_search,
            allow_reverse=allow_reverse,
            name_mode=name_mode,
            hard_limits=hard_limits,
            explain=explain,
            style=style,
            name=name,
            policy=policy,
            waypoints=waypoints,
            trunk=trunk,
            guide=guide,
            route_mode=route_mode,
            corner=corner,
        )

    def connect_net(
        self,
        endpoints: Sequence[PortRef],
        *,
        style: RouteStyle = "auto",
        name: str | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        waypoints: Sequence[Waypoint] | None = None,
        trunk: Trunk | None = None,
        guide: BuilderGuide | None = None,
        route_mode: RouteMode | None = None,
        root: PortRef | None = None,
        taps: Sequence[Tap] | None = None,
        tap_search: TapSearch | None = None,
        allow_reverse: bool | None = None,
        name_mode: Literal["automatic", "exact"] | None = None,
        hard_limits: HardLimits | None = None,
        explain: bool | None = None,
        corner: RouteCorner | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> None:
        """Connect 2–64 terminals along an optional trunk. Waypoints require two terminals."""
        self._patch.connect_net(
            self._endpoints(endpoints),
            avoid_labels=avoid_labels,
            label_policy=label_policy,
            quality=quality,
            forbid_unrelated_label_hits=forbid_unrelated_label_hits,
            keepouts=keepouts,
            forbid_dangling=forbid_dangling,
            root=self._endpoint(root) if root else None,
            taps=self._taps(taps),
            tap_search=tap_search,
            allow_reverse=allow_reverse,
            name_mode=name_mode,
            hard_limits=hard_limits,
            explain=explain,
            owner=self.selector,
            style=style,
            name=name,
            policy=policy,
            waypoints=waypoints,
            trunk=trunk,
            guide=guide,
            route_mode=route_mode,
            corner=corner,
        )

    def update_appearance(
        self,
        *,
        bindings: Sequence[AppearancePort],
        materialize_default: bool = False,
    ) -> None:
        """Preserve artwork and edit exact drawing positions. Defaults need explicit materialization."""
        self._patch.update_appearance(
            self.selector,
            bindings=cast(
                list[BindingEdit],
                [
                    _supplied(
                        pin=self._target(b.pin),
                        position=b.position,
                        side=b.side,
                        offset=b.offset,
                    )
                    for b in bindings
                ],
            ),
            materialize_default=materialize_default,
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
        replace_artwork: bool = False,
        require_all_pins: bool | None = None,
        ports: Sequence[AppearancePort] | None = None,
    ) -> None:
        """Draw a custom symbol before parent routing. Dimensions are multiples of 10 from 20 to 2000.

        Colors are RGB triples (0–255). Omit ports to generate all slots.
        For partial lists set require_all_pins=False. Replacing shapes requires replace_artwork=True.
        Existing parent wire coordinates stay fixed.
        """
        placements = [
            _supplied(
                pin=self._target(p.pin),
                side=p.side,
                offset=p.offset,
                position=p.position,
            )
            for p in ports or ()
        ]
        self._patch.set_appearance(
            self.selector,
            width=width,
            height=height,
            title=title,
            fill=fill,
            stroke=stroke,
            pin_labels=pin_labels,
            replace_artwork=replace_artwork,
            require_all_pins=require_all_pins,
            ports=cast(list[Binding], placements) if ports is not None else None,
        )

    def layout(
        self,
        nets: Sequence[Net] | None = None,
        pinned: Sequence[ComponentRef] | None = None,
        config: LayoutConfig = LayoutConfig(),
        *,
        columns: Sequence[Sequence[ComponentRef]] | None = None,
        partial_columns: Sequence[LayoutColumn] | None = None,
        lock_x: Sequence[ComponentRef] | None = None,
        lock_y: Sequence[ComponentRef] | None = None,
        keep_facing: Sequence[ComponentRef] | None = None,
        wire_action: WireAction | None = None,
        connectivity: LayoutConnectivity | None = None,
        text: LayoutText | None = None,
        single_fanout: FanoutMode | SingleFanout | None = None,
        avoid_labels: LabelAvoidance | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        align: Sequence[SheetAlignment | AlignConstraint] | None = None,
        distribute: Sequence[SheetDistribution | DistributeConstraint] | None = None,
    ) -> None:
        """Place this sheet. Explicit arguments override matching config fields."""

        def targets(refs: Sequence[ComponentRef] | None) -> list[Target] | None:
            return None if refs is None else [self._target(c) for c in refs]

        if columns is None:
            columns = config.columns
        if partial_columns is None:
            partial_columns = config.partial_columns
        partial: list[PartialColumn] | None = None
        if partial_columns is not None:
            partial = [
                {
                    "index": col["index"],
                    "members": [self._target(c) for c in col["members"]],
                }
                for col in partial_columns
            ]
        self._patch.layout_circuit(
            self.selector,
            None if nets is None else [self._endpoints(net) for net in nets],
            avoid_labels=config.avoid_labels if avoid_labels is None else avoid_labels,
            keepouts=config.keepouts if keepouts is None else keepouts,
            align=cast(Sequence[AlignConstraint] | None, config.align if align is None else align),
            distribute=cast(Sequence[DistributeConstraint] | None, config.distribute if distribute is None else distribute),
            pinned=targets(config.pinned if pinned is None else pinned),
            columns=None
            if columns is None
            else [[self._target(c) for c in col] for col in columns],
            partial_columns=partial,
            lock_x=targets(config.lock_x if lock_x is None else lock_x),
            lock_y=targets(config.lock_y if lock_y is None else lock_y),
            keep_facing=targets(
                config.keep_facing if keep_facing is None else keep_facing
            ),
            wire_action=config.wire_action if wire_action is None else wire_action,
            connectivity=config.connectivity if connectivity is None else connectivity,
            text=config.text if text is None else text,
            single_fanout=config.single_fanout
            if single_fanout is None
            else single_fanout,
            origin=config.origin,
            column_gap=config.column_gap,
            row_gap=config.row_gap,
        )

    def _taps(self, taps: Sequence[Tap] | None) -> list[TapRequest] | None:
        return (
            None
            if taps is None
            else [
                {
                    "endpoint": self._endpoint(t.endpoint),
                    "at": cast(PatchPoint, self._patch._encode(self.selector, t.at)),
                }
                for t in taps
            ]
        )

    @overload
    def disconnect_net(
        self,
        *,
        endpoints: Sequence[PortRef],
        components: Sequence[ComponentRef] | None = None,
        remove_tunnels: bool | None = None,
    ) -> None:
        """Remove wires on selected nets and optionally remove their tunnels."""

    @overload
    def disconnect_net(
        self,
        *,
        endpoints: Sequence[PortRef] | None = None,
        components: Sequence[ComponentRef],
        remove_tunnels: bool | None = None,
    ) -> None:
        """Remove wires on selected nets and optionally remove their tunnels."""

    def disconnect_net(
        self,
        *,
        endpoints: Sequence[PortRef] | None = None,
        components: Sequence[ComponentRef] | None = None,
        remove_tunnels: bool | None = None,
    ) -> None:
        """Remove wires on selected nets and optionally remove their tunnels."""
        self._patch._add(
            "disconnect_net",
            self.selector,
            endpoints=endpoints,
            components=components,
            remove_tunnels=remove_tunnels,
        )

    @overload
    def reroute_nets(
        self,
        *,
        endpoints: Sequence[PortRef],
        components: Sequence[ComponentRef] | None = None,
        moves: Sequence[SheetRerouteMove | RerouteMove] | None = None,
        net_overrides: Sequence[SheetNetOverride | NetOverride] | None = None,
        replace_tunnels: bool | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> None:
        """Move components and reroute their nets plus any explicit selections."""

    @overload
    def reroute_nets(
        self,
        *,
        endpoints: Sequence[PortRef] | None = None,
        components: Sequence[ComponentRef],
        moves: Sequence[SheetRerouteMove | RerouteMove] | None = None,
        net_overrides: Sequence[SheetNetOverride | NetOverride] | None = None,
        replace_tunnels: bool | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> None:
        """Move components and reroute their nets plus any explicit selections."""

    @overload
    def reroute_nets(
        self,
        *,
        endpoints: Sequence[PortRef] | None = None,
        components: Sequence[ComponentRef] | None = None,
        moves: Sequence[SheetRerouteMove | RerouteMove],
        net_overrides: Sequence[SheetNetOverride | NetOverride] | None = None,
        replace_tunnels: bool | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> None:
        """Move components and reroute their nets plus any explicit selections."""

    def reroute_nets(
        self,
        *,
        endpoints: Sequence[PortRef] | None = None,
        components: Sequence[ComponentRef] | None = None,
        moves: Sequence[SheetRerouteMove | RerouteMove] | None = None,
        net_overrides: Sequence[SheetNetOverride | NetOverride] | None = None,
        replace_tunnels: bool | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> None:
        """Move components and reroute their nets plus any explicit selections."""
        self._patch._add(
            "reroute_nets",
            self.selector,
            avoid_labels=avoid_labels,
            label_policy=label_policy,
            quality=quality,
            forbid_unrelated_label_hits=forbid_unrelated_label_hits,
            keepouts=keepouts,
            forbid_dangling=forbid_dangling,
            endpoints=endpoints,
            components=components,
            moves=moves,
            net_overrides=net_overrides,
            replace_tunnels=replace_tunnels,
            policy=policy.to_dict() if isinstance(policy, RoutingPolicy) else policy,
            order=order,
            explain=explain,
        )

    @overload
    def route_nets(
        self,
        nets: Sequence[Net],
        policy: RoutingPolicy | RoutingOptions | None = None,
        *,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        bundles: Sequence[SheetRouteBundle | RouteBundle] | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> None:
        """Route ordinary nets and optional ordered bundles together."""

    @overload
    def route_nets(
        self,
        nets: None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        *,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        bundles: Sequence[SheetRouteBundle | RouteBundle],
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> None:
        """Route ordered bundle lanes, optionally after ordinary nets."""

    def route_nets(
        self,
        nets: Sequence[Net] | None = None,
        policy: RoutingPolicy | RoutingOptions | None = None,
        *,
        order: Literal["request", "optimized"] | None = None,
        explain: bool | None = None,
        bundles: Sequence[SheetRouteBundle | RouteBundle] | None = None,
        avoid_labels: LabelAvoidance | None = None,
        label_policy: LabelPolicy | None = None,
        quality: RouteQuality | None = None,
        forbid_unrelated_label_hits: bool | None = None,
        keepouts: Sequence[KeepoutRect] | None = None,
        forbid_dangling: bool | None = None,
    ) -> None:
        """Route ordinary nets and optional ordered bundles together."""
        def request(net: Net) -> NetRequest:
            fields: dict[str, object] = {"endpoints": self._endpoints(net)}
            if isinstance(net, NetSpec):
                fields.update(
                    _supplied(
                        name=net.name,
                        style=net.style,
                        root=self._endpoint(net.root) if net.root else None,
                        taps=self._taps(net.taps),
                        tap_search=net.tap_search,
                        allow_reverse=net.allow_reverse,
                        name_mode=net.name_mode,
                        hard_limits=net.hard_limits,
                        forbid_dangling=net.forbid_dangling,
                        guide=net.guide,
                        waypoints=net.waypoints,
                        trunk=net.trunk,
                        route_mode=net.route_mode,
                        corner=net.corner,
                    )
                )
            return cast(NetRequest, _expand_guide(fields))

        def member(net: BundleNet | SheetBundleNet | Net) -> object:
            return net if isinstance(net, Mapping) else request(net)

        lanes = None if bundles is None else [
            {**bundle, "nets": [member(n) for n in bundle["nets"]]} for bundle in bundles
        ]
        self._patch._add(
            "route_nets",
            self.selector,
            nets=None if nets is None else [request(net) for net in nets],
            bundles=lanes,
            policy=policy.to_dict() if isinstance(policy, RoutingPolicy) else policy,
            order=order,
            explain=explain,
            avoid_labels=avoid_labels,
            label_policy=label_policy,
            quality=quality,
            forbid_unrelated_label_hits=forbid_unrelated_label_hits,
            keepouts=keepouts,
            forbid_dangling=forbid_dangling,
        )

    connect_nets = route_nets

    def partition(
        self,
        groups: Sequence[PartitionGroup] | None = None,
        policy: AuthoringPolicy | AuthoringOptions | None = None,
        name_prefix: str | None = None,
        *,
        appearance: CutAppearance | None = None,
        eligibility: Eligibility | None = None,
        order: Literal["request", "optimized"] | None = None,
        allow_reverse: bool | None = None,
    ) -> None:
        """Extract explicit groups or prepare a plan-only inference request.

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
            self.selector,
            cast(list[GroupRequest] | None, selections),
            policy,
            name_prefix,
            appearance=appearance,
            eligibility=eligibility,
            order=order,
            allow_reverse=allow_reverse,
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


class TriggerResetPulseStep(TypedDict):
    """Reload a pulse by component identity and optional instance path."""

    target: Selector | ComponentTarget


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
    """Require a predicate match by default when until is supplied."""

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
TriggerResetPulseOp = TypedDict("TriggerResetPulseOp", {"trigger_reset_pulse": TriggerResetPulseStep})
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
    | TriggerResetPulseOp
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
        """Require a match by the tick limit unless require_match is False."""
        if require_match is not None and until is None:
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
        target: Watch,
        value: int | None = None,
        *,
        unknown: bool | None = None,
        kind: str | None = None,
    ) -> SetInputOp:
        """Drive a known integer or unknown. Use kind="Pin" to narrow a label."""
        if (value is None and unknown is not True) or (
            value is not None and unknown is not None
        ):
            raise ValueError("Supply value or unknown=True.")
        if kind is not None:
            if isinstance(target, int):
                target = {"id": target, "kind": kind}
            elif isinstance(target, str):
                if len(target) == 34 and target.startswith("c-") and all(
                    c in "0123456789abcdef" for c in target[2:]
                ):
                    target = {"agent_id": target, "kind": kind}
                else:
                    target = {"label": target, "kind": kind}
            else:
                if "kind" in target and target["kind"] != kind:
                    raise ValueError("Conflicting set_input target kinds.")
                target = {**target, "kind": kind}
        return {
            "set_input": cast(
                InputStep, _supplied(target=target, value=value, unknown=unknown)
            )
        }

    @staticmethod
    def trigger_reset_pulse(target: Selector | ComponentTarget) -> TriggerResetPulseOp:
        """Reload the selected pulse and settle before the next test operation."""
        return {"trigger_reset_pulse": {"target": target}}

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

    capture: CaptureConfig
    report: bool
    observe: ObserveRequest
    explain_on_failure: OnFailure
    name: str
    checkpoint: str
    circuit: Selector
    reset: bool
    auto_settle: bool
    setup: Sequence[TestStep]
    trace_window: int
    watch: Sequence[Watch]
    vcd: VcdConfig


RamTarget: TypeAlias = Selector | Reference | ByLabel


def _u32(value: int) -> int:
    if type(value) is not int or not 0 <= value <= 0xFFFF_FFFF:
        raise ValueError("Expected an unsigned 32-bit integer.")
    return value


def _ram_target(lane: RamTarget, path: tuple[Selector, ...]) -> SignalTarget:
    if isinstance(lane, int):
        lane = {"id": lane}
    elif isinstance(lane, str):
        lane = {"label": lane}
    if len(lane) != 1 or not lane.keys() <= {"label", "id", "agent_id"}:
        raise ValueError("Select each byte lane by ID, agent_id or label.")
    key, value = next(iter(lane.items()))
    if key == "id":
        if type(value) is not int or value < 0:
            raise ValueError("Expected a numeric component ID.")
    elif not isinstance(value, str) or not value.strip():
        raise ValueError("Expected a nonblank label or agent_id.")
    target = cast(SignalTarget, dict(lane))
    if path:
        target["path"] = path
    return target


class ByteLaneRam:
    """Four byte-wide RAMs in little-endian order sharing a word index."""

    def __init__(
        self, lanes: Sequence[RamTarget], *, path: Sequence[Selector] | None = None
    ) -> None:
        """Select four distinct RAMs from least to most significant at one instance."""
        if len(lanes) != 4 or isinstance(lanes, str):
            raise ValueError("Expected four byte lanes.")
        if isinstance(path, str):
            raise TypeError("Supply an instance path as a sequence of selectors.")
        scope = tuple(path or ())
        self._targets = tuple(_ram_target(lane, scope) for lane in lanes)
        for i, target in enumerate(self._targets):
            if target in self._targets[:i]:
                raise ValueError("Byte lanes must be distinct.")

    def read_u32(self, sim: Simulation, word_index: int) -> int:
        """Read the byte at word_index in each live RAM and assemble a u32."""
        address = _u32(word_index)
        data = bytearray()
        for target in self._targets:
            result = sim.memory_read(
                address, id=target.get("id"), agent_id=target.get("agent_id"),
                label=target.get("label"), path=target.get("path"),
            )
            if result["kind"] != "RAM" or result["data_bits"] != 8:
                raise ValueError(f"Expected an 8-bit RAM at {target!r}.")
            data.append(result["words"][0])
        return int.from_bytes(data, "little")

    def assert_u32_steps(self, word_index: int, expected: int) -> list[AssertMemoryOp]:
        """Build four independent byte assertions at the same word index."""
        address = _u32(word_index)
        return [
            step.assert_memory(target.copy(), [byte], address=address)
            for target, byte in zip(self._targets, _u32(expected).to_bytes(4, "little"))
        ]

    @staticmethod
    def write_u32_words(
        words: Sequence[int],
    ) -> tuple[list[int], list[int], list[int], list[int]]:
        """Transpose u32s into four byte lists for memory_write in lane order."""
        lanes: tuple[list[int], list[int], list[int], list[int]] = ([], [], [], [])
        for word in words:
            for lane, byte in zip(lanes, _u32(word).to_bytes(4, "little")):
                lane.append(byte)
        return lanes


class Simulation:
    """Session-bound simulation. A committed document change invalidates its runtime and checkpoints."""

    project: Project

    def __init__(self, project: Project) -> None:
        """Bind to a project without opening a runtime. Also available as project.simulation."""
        self.project = project

    def _call(self, operation: str, **arguments: object) -> Mapping[str, object]:
        return self.project.call("simulation_" + operation, **_supplied(**arguments))

    def open(
        self,
        circuit: Selector | None = None,
        *,
        capture: CaptureConfig | None = None,
        report: bool = False,
        observe: ObserveRequest | None = None,
    ) -> SimOpenResult:
        """Select a root. Reopening retains its state. Supplying capture starts a new window."""
        return cast(
            SimOpenResult,
            self._call(
                "open", circuit=circuit, capture=capture, report=report or None, observe=observe
            ),
        )

    def checkpoint(
        self, label: str | None = None, *, report: bool = False
    ) -> CheckpointResult:
        """Save settled state with a label up to 128 characters and return checkpoint_id.

        Each session can retain up to 32 checkpoints totaling at most 64 MiB.
        """
        return cast(
            CheckpointResult,
            self._call("checkpoint", label=label, report=report or None),
        )

    def restore(self, checkpoint: str, *, report: bool = False) -> RestoreResult:
        """Restore a local checkpoint ID and return restored clock and propagation counters."""
        return cast(
            RestoreResult,
            self._call("restore", checkpoint=checkpoint, report=report or None),
        )

    def fork(self, checkpoint: str | None = None) -> Project:
        """Open an independent session from a checkpoint ID or current settled state.

        Use 'with sim.fork() as branch' to close the new session after use.
        """
        return Project(
            self.project.client,
            cast(ProjectInfo, self._call("fork", checkpoint=checkpoint)),
        )

    @overload
    def explain(
        self,
        target: Watch,
        *,
        bits: Sequence[int] | None = None,
        path: Sequence[Selector] | None = None,
        max_depth: int | None = None,
        max_nodes: int | None = None,
        expand_budget: bool = False,
        history: ExplainHistoryMode = "none",
        detail: Literal["full"] = "full",
    ) -> SignalExplanation:
        """Trace committed bits. With expand_budget, explicit maxima cap retries."""

    @overload
    def explain(
        self,
        target: Watch,
        *,
        bits: Sequence[int] | None = None,
        path: Sequence[Selector] | None = None,
        max_depth: int | None = None,
        max_nodes: int | None = None,
        expand_budget: bool = False,
        history: ExplainHistoryMode = "none",
        detail: Literal["summary"],
    ) -> SignalExplanationSummary:
        """Group stops and findings. With expand_budget, explicit maxima cap retries."""

    def explain(
        self,
        target: Watch,
        *,
        bits: Sequence[int] | None = None,
        path: Sequence[Selector] | None = None,
        max_depth: int | None = None,
        max_nodes: int | None = None,
        expand_budget: bool = False,
        history: ExplainHistoryMode = "none",
        detail: ExplainDetail = "full",
    ) -> SignalExplanation | SignalExplanationSummary:
        """Trace committed bits read-only. Use history="recent" for retained observations."""
        return cast(
            SignalExplanation | SignalExplanationSummary,
            self._call(
                "explain",
                target=target,
                bits=bits,
                path=path,
                max_depth=max_depth,
                max_nodes=max_nodes,
                expand_budget=expand_budget or None,
                history=history,
                detail=None if detail == "full" else detail,
            ),
        )

    def state(
        self,
        watch: Sequence[Watch] | None = None,
        path: Sequence[Selector] | None = None,
        *,
        observe: ObserveRequest | None = None,
        report: bool = False,
    ) -> SimStateResult:
        """Read a full state or compact ordered watch values, e.g. state(watch=["Y"]).

        A path of up to 32 instance selectors starts at the simulation root.
        """
        return cast(
            SimStateResult,
            self._call(
                "state", watch=watch, path=path, observe=observe, report=report or None
            ),
        )

    def set_input(
        self,
        value: int | None = None,
        *,
        unknown: bool | None = None,
        id: int | None = None,
        agent_id: str | None = None,
        label: str | None = None,
        kind: str | None = None,
        report: bool = False,
        observe: ObserveRequest | None = None,
    ) -> ControlResult:
        """Drive one input by ID, persistent ID or label, e.g. set_input(1, label="A").

        Supply an unsigned value fitting its width or unknown=True for X.
        Use kind="Pin" when a Tunnel has the same label.
        """
        return cast(
            ControlResult,
            self._call(
                "set_input",
                report=report or None,
                observe=observe,
                id=id,
                agent_id=agent_id,
                label=label,
                kind=kind,
                value=value,
                unknown=unknown,
            ),
        )

    def trigger_reset_pulse(
        self,
        target: Selector | ComponentTarget,
        *,
        report: bool = False,
        observe: ObserveRequest | None = None,
    ) -> ControlResult:
        """Reload a pulse, settle it and return the state of its instance."""
        return cast(
            ControlResult,
            self._call(
                "trigger_reset_pulse", target=target, report=report or None, observe=observe
            ),
        )

    def plugin_action(
        self,
        action: str,
        argument: str = "",
        *,
        id: int | None = None,
        agent_id: str | None = None,
        report: bool = False,
        observe: ObserveRequest | None = None,
    ) -> ControlResult:
        """Send a declared action and argument to a root plugin instance by ID."""
        return cast(
            ControlResult,
            self._call(
                "plugin_action",
                report=report or None,
                observe=observe,
                id=id,
                agent_id=agent_id,
                action=action,
                argument=argument,
            ),
        )

    def settle(
        self,
        *,
        observe: ObserveRequest | None = None,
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
        observe: ObserveRequest | None = None,
        report: bool = False,
        path: Sequence[Selector] | None = None,
    ) -> ControlResult:
        """Advance one Stable batch and inspect state.pending_count."""
        return cast(
            ControlResult,
            self._call("step", observe=observe, report=report or None, path=path),
        )

    def tick(
        self, *, report: bool = False, observe: ObserveRequest | None = None
    ) -> ControlResult:
        """Advance the clock by one tick and return the resulting state."""
        return cast(
            ControlResult, self._call("tick", report=report or None, observe=observe)
        )

    def run(
        self,
        ticks: int | None = None,
        *,
        capture: CaptureConfig | None = None,
        watch: Sequence[Watch] | None = None,
        until: Condition | None = None,
        require_match: bool | None = None,
        stop_on_breakpoint: bool = True,
        path: Sequence[Selector] | None = None,
        sample_every: int | None = None,
        trace_window: int | None = None,
        include_state: bool = False,
        state_scope: StateScope | None = None,
        observe: ObserveRequest | None = None,
        vcd: VcdConfig | None = None,
    ) -> SimRunResult:
        """Advance 1–1000000 ticks, or zero with until to check the initial boundary.

        watch alone returns final readings. Opt into periodic trace with sample_every.
        run(6, watch=[3], sample_every=2) returns three trace samples.
        capture and its edge_summary work independently of trace sampling.
        Supply ticks with until. Unmatched deadlines raise CliError by default.
        A new breakpoint returns its hits before the deadline unless stop_on_breakpoint=False.
        With include_state, the full state follows path unless state_scope="root".
        Supplying capture starts a new window that continues after the run.
        """
        if until is not None and ticks is None:
            raise ValueError("until requires an explicit ticks limit.")
        if require_match is not None and until is None:
            raise ValueError("require_match requires until.")
        if state_scope is not None and not include_state:
            raise ValueError("state_scope requires include_state=True.")
        return cast(
            SimRunResult,
            self._call(
                "run",
                capture=capture,
                ticks=ticks,
                watch=watch,
                until=until,
                require_match=require_match,
                stop_on_breakpoint=stop_on_breakpoint,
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
        capture: CaptureConfig | None = None,
        circuit: Selector | None = None,
        reset: bool | None = None,
        auto_settle: bool | None = None,
        setup: Sequence[TestStep] | None = None,
        explain_on_failure: OnFailure | None = None,
        trace_window: int | None = None,
        watch: Sequence[Watch] | None = None,
        vcd: VcdConfig | None = None,
        report: bool = False,
        observe: ObserveRequest | None = None,
    ) -> SimTestResult:
        """Run one isolated test. Inspect passed and failure for assertion mismatches."""
        return cast(
            SimTestResult,
            self._call(
                "test",
                capture=capture,
                report=report or None,
                observe=observe,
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
        capture: CaptureConfig | None = None,
        jobs: int | None = None,
        circuit: Selector | None = None,
        checkpoint: str | None = None,
        reset: bool | None = None,
        auto_settle: bool | None = None,
        watch: Sequence[Watch] | None = None,
        fail_fast: bool = False,
        explain_on_failure: OnFailure | None = None,
        trace_window: int | None = None,
        results: Literal["all", "failures"] | None = None,
        report: bool = False,
        observe: ObserveRequest | None = None,
    ) -> SimBatchResult:
        """Run 1–256 independent cases with 1–64 jobs. Results stay in input order.

        Use checkpoint to share a starting state and fail_fast to skip pending work after failure.
        """
        return cast(
            SimBatchResult,
            self._call(
                "batch",
                capture=capture,
                report=report or None,
                observe=observe,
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

    @overload
    def truth_table(
        self,
        circuit: Selector | None = None,
        *,
        fixed_inputs: Vector | None = None,
        strategy: TruthTableStrategy = "binary",
        vectors: Sequence[Vector] | None = None,
        four_state_corners: bool = False,
        max_evaluated: int | None = None,
        max_rows: int = 1024,
        rows: Literal["all", "abnormal"] = "all",
        issues: Sequence[Literal["x", "e"]] = ("x", "e"),
        plan_only: Literal[False] = False,
    ) -> TruthTableResult:
        """Sweep binary inputs or supply assignments with strategy="vectors".

        max_evaluated defaults to max_rows for all rows or 262144 for abnormal rows.
        Check truncated for additional matches. Live state and history are unchanged.
        """

    @overload
    def truth_table(
        self,
        circuit: Selector | None = None,
        *,
        fixed_inputs: Vector | None = None,
        strategy: TruthTableStrategy = "binary",
        vectors: Sequence[Vector] | None = None,
        four_state_corners: bool = False,
        max_evaluated: int | None = None,
        max_rows: int = 1024,
        rows: Literal["all", "abnormal"] = "all",
        issues: Sequence[Literal["x", "e"]] = ("x", "e"),
        plan_only: Literal[True],
    ) -> TruthTablePlan:
        """Validate columns and assignments and estimate cost without evaluating rows."""

    @overload
    def truth_table(
        self,
        circuit: Selector | None = None,
        *,
        fixed_inputs: Vector | None = None,
        strategy: TruthTableStrategy = "binary",
        vectors: Sequence[Vector] | None = None,
        four_state_corners: bool = False,
        max_evaluated: int | None = None,
        max_rows: int = 1024,
        rows: Literal["all", "abnormal"] = "all",
        issues: Sequence[Literal["x", "e"]] = ("x", "e"),
        plan_only: bool,
    ) -> TruthTableResult | TruthTablePlan:
        """Select a preflight plan or an executed result at runtime."""

    def truth_table(
        self,
        circuit: Selector | None = None,
        *,
        fixed_inputs: Vector | None = None,
        strategy: TruthTableStrategy = "binary",
        vectors: Sequence[Vector] | None = None,
        four_state_corners: bool = False,
        max_evaluated: int | None = None,
        max_rows: int = 1024,
        rows: Literal["all", "abnormal"] = "all",
        issues: Sequence[Literal["x", "e"]] = ("x", "e"),
        plan_only: bool = False,
    ) -> TruthTableResult | TruthTablePlan:
        """Sweep binary inputs or supply assignments with strategy="vectors".

        max_evaluated defaults to max_rows for all rows or 262144 for abnormal rows.
        Check truncated for additional matches. Live state and history are unchanged.
        """
        return cast(
            TruthTableResult | TruthTablePlan,
            self._call(
                "truth_table",
                circuit=circuit,
                fixed_inputs=fixed_inputs,
                strategy=strategy,
                vectors=vectors,
                four_state_corners=four_state_corners,
                max_evaluated=max_evaluated,
                max_rows=max_rows,
                rows=rows,
                issues=issues,
                plan_only=plan_only,
            ),
        )

    @overload
    def equivalence(
        self,
        circuit_a: Selector | None = None,
        circuit_b: Selector | None = None,
        other_path: File | None = None,
        *,
        fixed_inputs: Vector | None = None,
        strategy: EquivalenceStrategy = "binary",
        vectors: Sequence[Vector] | None = None,
        samples: int | None = None,
        seed: int | None = None,
        four_state_corners: bool = False,
        match: PinMatchMode = "labels",
        pin_map: PinMap | None = None,
        max_counterexamples: int | None = None,
        max_evaluated: int = 262_144,
        plan_only: Literal[False] = False,
    ) -> EquivalenceResult:
        """Compare combinational definitions by unique labels unless another match mode is selected.

        Binary exhausts the free inputs. Only sampled accepts samples and seed.
        Use strategy="vectors" for supplied assignments. Check proof for coverage.
        """

    @overload
    def equivalence(
        self,
        circuit_a: Selector | None = None,
        circuit_b: Selector | None = None,
        other_path: File | None = None,
        *,
        fixed_inputs: Vector | None = None,
        strategy: EquivalenceStrategy = "binary",
        vectors: Sequence[Vector] | None = None,
        samples: int | None = None,
        seed: int | None = None,
        four_state_corners: bool = False,
        match: PinMatchMode = "labels",
        pin_map: PinMap | None = None,
        max_counterexamples: int | None = None,
        max_evaluated: int = 262_144,
        plan_only: Literal[True],
    ) -> EquivalencePlan:
        """Resolve paired pins and estimate cost without returning a verdict."""

    @overload
    def equivalence(
        self,
        circuit_a: Selector | None = None,
        circuit_b: Selector | None = None,
        other_path: File | None = None,
        *,
        fixed_inputs: Vector | None = None,
        strategy: EquivalenceStrategy = "binary",
        vectors: Sequence[Vector] | None = None,
        samples: int | None = None,
        seed: int | None = None,
        four_state_corners: bool = False,
        match: PinMatchMode = "labels",
        pin_map: PinMap | None = None,
        max_counterexamples: int | None = None,
        max_evaluated: int = 262_144,
        plan_only: bool,
    ) -> EquivalenceResult | EquivalencePlan:
        """Select a preflight plan or an executed result at runtime."""

    def equivalence(
        self,
        circuit_a: Selector | None = None,
        circuit_b: Selector | None = None,
        other_path: File | None = None,
        *,
        fixed_inputs: Vector | None = None,
        strategy: EquivalenceStrategy = "binary",
        vectors: Sequence[Vector] | None = None,
        samples: int | None = None,
        seed: int | None = None,
        four_state_corners: bool = False,
        match: PinMatchMode = "labels",
        pin_map: PinMap | None = None,
        max_counterexamples: int | None = None,
        max_evaluated: int = 262_144,
        plan_only: bool = False,
    ) -> EquivalenceResult | EquivalencePlan:
        """Compare combinational definitions by unique labels unless another match mode is selected.

        Binary exhausts the free inputs. Only sampled accepts samples and seed.
        Use strategy="vectors" for supplied assignments. Check proof for coverage.
        """
        return cast(
            EquivalenceResult | EquivalencePlan,
            self.project.call(
                "circuit_equivalence",
                **_supplied(
                    circuit_a=circuit_a,
                    circuit_b=circuit_b,
                    other_path=other_path,
                    fixed_inputs=fixed_inputs,
                    strategy=strategy,
                    vectors=vectors,
                    samples=samples,
                    seed=seed,
                    four_state_corners=four_state_corners,
                    match=match,
                    pin_map=pin_map,
                    max_counterexamples=max_counterexamples,
                    max_evaluated=max_evaluated,
                    plan_only=plan_only,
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
        report: bool = False,
        observe: ObserveRequest | None = None,
    ) -> MemoryWriteResult:
        """Edit runtime RAM using words, fill plus count, clear=True or a hex image. Document ROM stays fixed."""
        return cast(
            MemoryWriteResult,
            self._call(
                "memory_write",
                report=report or None,
                observe=observe,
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

    def reset(
        self, *, report: bool = False, observe: ObserveRequest | None = None
    ) -> ControlResult:
        """Reset the active simulation and return the resulting state."""
        return cast(
            ControlResult, self._call("reset", report=report or None, observe=observe)
        )

    def set_enabled(
        self,
        enabled: bool,
        *,
        report: bool = False,
        observe: ObserveRequest | None = None,
    ) -> ControlResult:
        """Pause or resume automatic propagation and return the resulting state."""
        return cast(
            ControlResult,
            self._call(
                "set_enabled", enabled=enabled, report=report or None, observe=observe
            ),
        )
