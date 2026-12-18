"""Typed, synchronous Logisim Agent client for Python 3.10+.

Use 'with managed() as ctx' under 'logisim-agent script run', or
'with Agent(binary=...) as agent' to own a standalone CLI process.
Make one call at a time per client. Close project contexts before the client.
All tool results are the envelope's data. Tool failures raise AgentError.
"""

from __future__ import annotations

import json
import os
import socket
import subprocess
from collections.abc import Sequence
from contextlib import AbstractContextManager
from dataclasses import asdict, dataclass, field
from pathlib import Path
from typing import Any, BinaryIO, Literal

Data = dict[str, Any]
File = str | Path
Point = tuple[int, int] | list[int]
Selector = int | str
Mode = Literal["auto", "stable", "event"]
Fallback = Literal["error", "tunnel"]


class AgentError(Exception):
    """A protocol failure. Inspect details for the operation index or candidates."""

    code: str
    message: str
    details: Data

    def __init__(self, code: str, message: str, details: Data | None = None) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message
        self.details = details or {}


@dataclass
class RoutingPolicy:
    """Routing preferences forwarded by the host. Optional limits default to None."""

    tunnel_policy: Literal["never", "global_only", "congested", "auto"] = "never"
    preset: Literal["compact", "balanced", "low_crossing", "zero_tunnel"] = "balanced"
    max_wire_span: int | None = None
    max_crossings: int | None = None
    max_fanout_direct: int | None = None
    congestion_passes: int = 4

    def to_dict(self) -> Data:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: Data) -> RoutingPolicy:
        return cls(**data)


@dataclass
class SubcircuitPolicy:
    """Optional partitioning limits for script authors."""

    auto_subcircuits: bool = False
    max_components_per_sheet: int | None = None
    max_external_ports: int | None = None

    def to_dict(self) -> Data:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: Data) -> SubcircuitPolicy:
        return cls(**data)


@dataclass
class AuthoringPolicy:
    """Typed options corresponding to the host's validated policy JSON."""

    routing: RoutingPolicy = field(default_factory=RoutingPolicy)
    subcircuits: SubcircuitPolicy = field(default_factory=SubcircuitPolicy)

    def to_dict(self) -> Data:
        return asdict(self)

    @classmethod
    def from_dict(cls, data: Data) -> AuthoringPolicy:
        args = dict(data)
        return cls(
            routing=RoutingPolicy.from_dict(args.pop("routing", {})),
            subcircuits=SubcircuitPolicy.from_dict(args.pop("subcircuits", {})),
            **args,
        )


def _supplied(**fields: Any) -> Data:
    # Protocol v1 distinguishes an omitted argument from explicit JSON null.
    return {key: value for key, value in fields.items() if value is not None}


class Agent(AbstractContextManager["Agent"]):
    """One CLI process or one authenticated managed connection."""

    _process: subprocess.Popen[bytes] | None
    _reader: BinaryIO
    _writer: BinaryIO

    def __init__(
        self,
        binary: File = "logisim-agent",
        *,
        root: File | None = None,
        wasm_cache: File | None = None,
        memory_limit_mib: int | None = None,
    ) -> None:
        command = [str(binary)]
        for flag, value in (
            ("--root", root),
            ("--wasm-cache", wasm_cache),
            ("--memory-limit-mib", memory_limit_mib),
        ):
            if value is not None:
                command.extend((flag, str(value)))
        self._process = subprocess.Popen(
            [*command, "cli"], stdin=subprocess.PIPE, stdout=subprocess.PIPE
        )
        assert self._process.stdout is not None and self._process.stdin is not None
        self._reader = self._process.stdout
        self._writer = self._process.stdin

    @classmethod
    def _connect(cls, address: str, token: str) -> Agent:
        host, port = address.rsplit(":", 1)
        if host != "127.0.0.1":
            raise AgentError("invalid_arguments", "Expected a local Agent bridge.")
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
        self.close()

    def close(self) -> None:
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
            raise AgentError("worker_stopped", "The Agent closed the connection.")
        reply = json.loads(line)
        if not reply["ok"]:
            raise AgentError(**reply["error"])
        return reply["data"]

    def call(self, tool: str, **arguments: Any) -> Data:
        """Call any tool with its protocol argument names, including explicit nulls."""
        return self._exchange({"tool": tool, "arguments": arguments})

    def create(
        self, path: File, main: str | None = None, id_seed: str | None = None
    ) -> Project:
        """Start an unsaved .lrs project. Supply id_seed for repeatable IDs."""
        return Project(
            self,
            self.call(
                "project_create", path=path, **_supplied(main=main, id_seed=id_seed)
            ),
        )

    def open(self, path: File) -> Project:
        return Project(self, self.call("project_open", path=path))


@dataclass
class Context(AbstractContextManager["Context"]):
    """Managed connection and the resolved paths supplied to script run."""

    agent: Agent
    policy: AuthoringPolicy
    output: Path | None
    root: Path | None
    policy_fields: frozenset[str] = frozenset()

    def __exit__(self, *exc: object) -> None:
        self.close()

    def close(self) -> None:
        self.agent.close()


def connect() -> Context:
    """Authenticate using the current script host environment."""
    env = os.environ
    try:
        address = env["LOGISIM_AGENT_ADDR"]
        token = env["LOGISIM_AGENT_TOKEN"]
        policy = AuthoringPolicy.from_dict(json.loads(env["LOGISIM_AGENT_POLICY"]))
    except KeyError as exc:
        raise AgentError(
            "unavailable", "Launch with logisim-agent script run."
        ) from exc
    output = env.get("LOGISIM_AGENT_OUTPUT")
    root = env.get("LOGISIM_AGENT_ROOT")
    return Context(
        Agent._connect(address, token),
        policy,
        Path(output) if output else None,
        Path(root) if root else None,
        frozenset(json.loads(env.get("LOGISIM_AGENT_POLICY_FIELDS", "[]"))),
    )


def managed() -> Context:
    return connect()


class Project(AbstractContextManager["Project"]):
    """A session. Closing discards unsaved edits. Call save() explicitly."""

    agent: Agent
    session_id: str
    info: Data
    simulation: Simulation

    def __init__(self, agent: Agent, info: Data) -> None:
        self.agent = agent
        self.info = info
        self.session_id = info["session_id"]
        self.simulation = Simulation(self)
        self._closed = False

    def __exit__(self, *exc: object) -> None:
        self.close()

    def close(self) -> None:
        if not self._closed:
            self.call("project_close")
            self._closed = True

    def call(self, tool: str, **arguments: Any) -> Data:
        return self.agent.call(tool, session=self.session_id, **arguments)

    def snapshot(self) -> Data:
        return self.call("project_snapshot")

    def netlist(self, circuit: Selector | None = None) -> Data:
        return self.call("project_netlist", **_supplied(circuit=circuit))

    def metrics(self, circuit: Selector | None = None) -> Data:
        """Measure one circuit or all definitions in the current document."""
        return self.call("project_metrics", **_supplied(circuit=circuit))

    def check(self, circuit: Selector | None = None) -> Data:
        """Read electrical diagnostics. Check result["ok"] for circuit errors."""
        return self.call("project_check", **_supplied(circuit=circuit))

    def patch(
        self,
        ops: PatchBuilder | Sequence[Data],
        dry_run: bool = False,
        expected_sha256: str | None = None,
    ) -> Data:
        """Preview or commit an atomic batch. Applied edits invalidate simulation."""
        return self.call(
            "project_patch",
            ops=ops.ops if isinstance(ops, PatchBuilder) else ops,
            dry_run=dry_run,
            **_supplied(expected_sha256=expected_sha256),
        )

    def save(self, expected_sha256: str | None = None, backup: bool = True) -> Data:
        return self.call(
            "project_save", backup=backup, **_supplied(expected_sha256=expected_sha256)
        )

    def convert(
        self,
        output: File,
        expected_output_sha256: str | None = None,
        backup: bool = True,
    ) -> Data:
        """Write a separate copy while keeping the current session binding."""
        return self.call(
            "project_convert",
            output=output,
            backup=backup,
            **_supplied(expected_output_sha256=expected_output_sha256),
        )


class PatchBuilder:
    """Build a single atomic batch. A string circuit is a batch-local alias.

    Use endpoint dictionaries such as {"alias": "a", "port": "io"}.
    Pass policy=ctx.policy to opt into tunnel fallback on blocked routes
    under congested or auto. Per-operation fallback always wins.
    """

    ops: list[Data]
    fallback: Fallback

    def __init__(
        self, circuit: Selector = 1, *, policy: AuthoringPolicy | None = None
    ) -> None:
        self.ops = []
        self._circuit = circuit
        self._policy = policy
        self.fallback = "error"
        if (
            policy
            and policy.routing.preset != "zero_tunnel"
            and policy.routing.tunnel_policy in ("congested", "auto")
        ):
            self.fallback = "tunnel"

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
        self.ops.append({"op": op, **_supplied(**fields)})
        return self

    def add_circuit(self, name: str, alias: str | None = None) -> PatchBuilder:
        return self._add("add_circuit", name=name, alias=alias)

    def add_component(
        self,
        kind: str,
        position: Point,
        *,
        alias: str | None = None,
        properties: Data | None = None,
        circuit: Selector | None = None,
        **target: Any,
    ) -> PatchBuilder:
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
        return self._add("set_appearance", circuit, **layout)

    def reset_appearance(self, circuit: Selector | None = None) -> PatchBuilder:
        return self._add("reset_appearance", circuit)

    def connect_ports(
        self,
        source: Data,
        target: Data,
        *,
        circuit: Selector | None = None,
        fallback: Fallback | None = None,
        **options: Any,
    ) -> PatchBuilder:
        return self._add(
            "connect_ports",
            circuit,
            **{"from": source, "to": target},
            fallback=fallback,
            **options,
        )

    def connect_net(
        self,
        endpoints: Sequence[Data],
        *,
        circuit: Selector | None = None,
        fallback: Fallback | None = None,
        **options: Any,
    ) -> PatchBuilder:
        return self._add(
            "connect_net", circuit, endpoints=endpoints, fallback=fallback, **options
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
        policy: RoutingPolicy | Data | None = None,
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
        policy: AuthoringPolicy | Data | None = None,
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
        fallback: Fallback | None = None,
        position: Point | None = None,
    ) -> PatchBuilder:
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
        return self._add("remove_component", circuit, **target)

    def add_wire(
        self, start: Point, end: Point, circuit: Selector | None = None
    ) -> PatchBuilder:
        return self._add("add_wire", circuit, **{"from": start, "to": end})

    def remove_wire(
        self, *, circuit: Selector | None = None, **target: Any
    ) -> PatchBuilder:
        return self._add("remove_wire", circuit, **target)


class Simulation:
    """Session-bound simulation controls. A fork owns a separate Project."""

    project: Project

    def __init__(self, project: Project) -> None:
        self.project = project

    def _call(self, operation: str, **arguments: Any) -> Data:
        return self.project.call("simulation_" + operation, **_supplied(**arguments))

    def open(self, circuit: Selector | None = None, mode: Mode = "auto") -> Data:
        return self._call("open", circuit=circuit, mode=mode)

    def checkpoint(self, label: str | None = None) -> Data:
        return self._call("checkpoint", label=label)

    def restore(self, checkpoint: str) -> Data:
        return self._call("restore", checkpoint=checkpoint)

    def fork(self, checkpoint: str | None = None) -> Project:
        """Create an independent session from a checkpoint or current settled state."""
        return Project(self.project.agent, self._call("fork", checkpoint=checkpoint))

    def state(
        self, watch: Sequence[Any] | None = None, path: Sequence[Selector] | None = None
    ) -> Data:
        return self._call("state", watch=watch, path=path)

    def set_input(
        self,
        value: int | None = None,
        *,
        unknown: bool | None = None,
        id: int | None = None,
        agent_id: str | None = None,
        label: str | None = None,
    ) -> Data:
        return self._call(
            "set_input",
            id=id,
            agent_id=agent_id,
            label=label,
            value=value,
            unknown=unknown,
        )

    def plugin_action(
        self,
        action: str,
        argument: str = "",
        *,
        id: int | None = None,
        agent_id: str | None = None,
    ) -> Data:
        return self._call(
            "plugin_action", id=id, agent_id=agent_id, action=action, argument=argument
        )

    def settle(self) -> Data:
        return self._call("settle")

    def step(self) -> Data:
        return self._call("step")

    def tick(self) -> Data:
        return self._call("tick")

    def run(
        self,
        ticks: int | None = None,
        *,
        watch: Sequence[Any] | None = None,
        until: Data | None = None,
        **options: Any,
    ) -> Data:
        return self._call("run", ticks=ticks, watch=watch, until=until, **options)

    def test(self, steps: Sequence[Data], **options: Any) -> Data:
        """Run isolated vectors. Check result["passed"] for assertion failures."""
        return self._call("test", steps=steps, **options)

    def batch(
        self, cases: Sequence[Data], *, jobs: int | None = None, **options: Any
    ) -> Data:
        return self._call("batch", cases=cases, jobs=jobs, **options)

    def truth_table(self, circuit: Selector | None = None, **options: Any) -> Data:
        return self._call("truth_table", circuit=circuit, **options)

    def equivalence(
        self,
        circuit_a: Selector | None = None,
        circuit_b: Selector | None = None,
        other_path: File | None = None,
        **options: Any,
    ) -> Data:
        return self.project.call(
            "circuit_equivalence",
            **_supplied(
                circuit_a=circuit_a,
                circuit_b=circuit_b,
                other_path=other_path,
                **options,
            ),
        )

    def memory_read(
        self,
        address: int | None = None,
        count: int | None = None,
        **target: Any,
    ) -> Data:
        return self._call("memory_read", address=address, count=count, **target)

    def memory_write(
        self,
        words: Sequence[int | str] | None = None,
        *,
        hex_path: File | None = None,
        **options: Any,
    ) -> Data:
        return self._call("memory_write", words=words, hex_path=hex_path, **options)

    def reset(self) -> Data:
        return self._call("reset")

    def set_enabled(self, enabled: bool) -> Data:
        return self._call("set_enabled", enabled=enabled)
