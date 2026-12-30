use super::BIN;
use serde_json::Value;
use std::{fs, path::PathBuf, process::Command};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("cli-sdk-{:016x}", getrandom::u64().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
    fn run(&self, args: &[&str]) -> Value {
        let output = Command::new(BIN)
            .arg("--root")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap();
        let data: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|_| panic!("{args:?}: {output:?}"));
        assert_eq!(data["ok"], output.status.success(), "{args:?} {data}");
        data
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn raw(args: &[&str]) -> String {
    let result = Command::new(BIN).args(args).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn standalone_guide_recipes_run_with_the_exported_sdk() {
    use std::env;

    let fixture = Fixture::new();
    let sdk = fixture.run(&["python", "sdk", "--output", "slew.py"]);
    assert_eq!(sdk["ok"], true, "{sdk}");
    let guide = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/python-sdk.md"),
    )
    .unwrap()
    .replace("\r\n", "\n");
    // Client() resolves slew-cli on PATH. Prefer the binary under test.
    let bin_dir = std::path::Path::new(BIN).parent().unwrap().to_owned();
    let path = env::join_paths(
        std::iter::once(bin_dir).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    fs::write(
        fixture.0.join("lumen-io.wasm"),
        slew_plugin_fixtures::text_io(),
    )
    .unwrap();
    for name in [
        "storage.py",
        "frames.py",
        "instruments.py",
        "fields.py",
        "phase.py",
        "store.py",
        "ergonomics.py",
    ] {
        let marker = format!("```python\n# {name}\n");
        let (_, block) = guide
            .split_once(&marker)
            .unwrap_or_else(|| panic!("Missing {name}"));
        let (source, _) = block.split_once("\n```").expect("closing code fence");
        fs::write(fixture.0.join(name), source).unwrap();
        let result = Command::new(if cfg!(windows) { "python" } else { "python3" })
            .current_dir(&fixture.0)
            .env("PATH", &path)
            .args(["-E", "-B", name])
            .output()
            .unwrap();
        assert!(result.status.success(), "{name}: {result:?}");
    }
    assert!(fixture.0.join("store.png").is_file());
}

// Ask the actual Serde decoder for its wire names, including renames and aliases.
fn wire_names<T: serde::de::DeserializeOwned>(tag: Option<&str>) -> &'static [&'static str] {
    use serde::de::value::{MapDeserializer, StrDeserializer};
    #[derive(Debug)]
    struct Variants(&'static [&'static str]);
    impl std::fmt::Display for Variants {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{:?}", self.0)
        }
    }
    impl std::error::Error for Variants {}
    impl serde::de::Error for Variants {
        fn custom<M: std::fmt::Display>(message: M) -> Self {
            panic!("expected an unknown variant, got {message}")
        }
        fn unknown_variant(_: &str, expected: &'static [&'static str]) -> Self {
            Self(expected)
        }
    }
    let result = match tag {
        Some(key) => T::deserialize(MapDeserializer::new(std::iter::once((key, "")))),
        None => T::deserialize(StrDeserializer::new("")),
    };
    match result {
        Err(Variants(names)) => names,
        Ok(_) => panic!("unexpectedly accepted an empty variant"),
    }
}

#[test]
fn bundled_sdk_and_stubs_match_and_run_standalone() {
    let fixture = Fixture::new();
    let sdk = ["python", "sdk", "--output", "slew.py"];
    let exported = fixture.run(&sdk);
    assert_eq!(exported["ok"], true, "{exported}");
    let source = raw(&["python", "sdk"]);
    assert_eq!(source, include_str!("../../../python/slew.py"));
    assert_eq!(
        fs::read_to_string(fixture.0.join("slew.py")).unwrap(),
        source
    );
    assert_eq!(fixture.run(&sdk)["error"]["code"], "conflict");
    assert_eq!(
        fixture.run(&["python", "stubs", "--output", "slew.pyi"])["ok"],
        true
    );
    let stubs = raw(&["python", "stubs"]);
    assert_eq!(stubs, include_str!("../../../python/slew.pyi"));
    assert_eq!(
        fs::read_to_string(fixture.0.join("slew.pyi")).unwrap(),
        stubs
    );
    fs::write(
        fixture.0.join("input.wasm"),
        slew_plugin_fixtures::keyboard(),
    )
    .unwrap();
    let result = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .current_dir(&fixture.0)
        .arg("-c")
        .arg(
            r#"
import ast, copy, hashlib, inspect, json, sys, typing
from pathlib import Path
import slew as sdk

source = Path("slew.py").read_bytes()
assert hashlib.sha256(source).hexdigest() == sys.argv[2]

def positional(fn):
    args = copy.copy(fn.args)
    args.kwonlyargs, args.kw_defaults = [], []
    return ast.dump(args)

def implementation(key, variants, impl):
    # Stubs omit the implementation. Verify its combined signature too, including
    # keyword-only alternatives (ROM sources) and literal-dependent return types.
    def keywords(fn):
        return {arg.arg: (arg.annotation, default)
                for arg, default in zip(fn.args.kwonlyargs, fn.args.kw_defaults)}
    def union(node):
        if isinstance(node, ast.BinOp) and isinstance(node.op, ast.BitOr):
            return union(node.left) | union(node.right)
        if isinstance(node, ast.Name) and node.id in {"SnapshotDetail", "ExplainDetail"}:
            return {f"Literal[{value!r}]" for value in typing.get_args(getattr(sdk, node.id))}
        return {ast.unparse(node)}
    actual = keywords(impl)
    choices = [keywords(fn) for fn in variants]
    assert set(actual) == set().union(*choices), key
    assert union(impl.returns) == set().union(*(union(fn.returns) for fn in variants)), key
    for fn in variants:
        assert type(fn) is type(impl), key
        if key in {"Client.component_catalog", "Project.catalog"} and "wasm" in keywords(fn):
            # Wasm catalogs exclude a built-in kind.
            combined = copy.deepcopy(fn)
            kind = combined.args.args[1]
            assert kind.arg == "kind" and ast.unparse(kind.annotation) == "None"
            assert union(impl.args.args[1].annotation) == {"str", "None"}
            kind.annotation = impl.args.args[1].annotation
            assert positional(combined) == positional(impl), key
        elif key.endswith(".route_nets"):
            # The bundle-only overload makes the positional nets list optional.
            combined = copy.deepcopy(fn)
            index = next(i for i, arg in enumerate(fn.args.args) if arg.arg == "nets")
            param = combined.args.args[index]
            if isinstance(param.annotation, ast.Constant):
                assert param.annotation.value is None
                assert ast.unparse(fn.args.defaults[0]) == "None"
                param.annotation = impl.args.args[index].annotation
            else:
                param.annotation = ast.BinOp(param.annotation, ast.BitOr(), ast.Constant(None))
                combined.args.defaults.insert(0, ast.Constant(None))
            assert positional(combined) == positional(impl), key
        else:
            assert positional(fn) == positional(impl), key
    for name, (annotation, default) in actual.items():
        types, defaults = set(), set()
        for choice in choices:
            if name not in choice:
                types.add("None")
                defaults.add("None")
                continue
            value, option = choice[name]
            types.update(union(value))
            if option is not None:
                defaults.add(ast.unparse(option))
        if "bool" in types:
            types -= {"Literal[True]", "Literal[False]"}
        assert union(annotation) == types, (key, name, types)
        assert defaults == ({ast.unparse(default)} if default is not None else set()), (key, name)

class RecursiveAlias(ast.NodeTransformer):
    def visit_Constant(self, node):
        if node.value == "JsonValue":
            return ast.Name(id="JsonValue", ctx=ast.Load())
        return node

def signatures(tree, *, stub):
    result = {}
    def visit(nodes, prefix):
        overloads = {}
        for node in nodes:
            if isinstance(node, ast.AnnAssign):
                name = node.target.id
                if name.startswith("_"):
                    continue
                # Stubs use ... for the two factory defaults. Check their actual factories.
                if isinstance(node.value, ast.Call) and ast.unparse(node.value.func) == "field":
                    assert ast.unparse(node.value) == f"field(default_factory={ast.unparse(node.annotation)})"
                    node.value = ast.Constant(Ellipsis)
                if name == "JsonValue":
                    node.value = RecursiveAlias().visit(node.value)
            elif isinstance(node, ast.Assign):
                # Includes functional TypedDicts with Python keywords as fields.
                name = ast.unparse(node.targets[0])
            elif isinstance(node, (ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
                name = node.name
                key = prefix + name
                if not isinstance(node, ast.ClassDef) and name.startswith("_") and not name.startswith("__"):
                    continue
                assert ast.get_docstring(node), key
                if isinstance(node, ast.ClassDef):
                    # Include private TypedDict bases, total=, field order and decorators.
                    for base in node.bases:
                        if isinstance(base, ast.Subscript) and isinstance(base.slice, ast.Constant):
                            assert base.slice.value == name
                            base.slice = ast.Name(id=name, ctx=ast.Load())
                    visit(node.body, key + ".")
                    node.body = [n for n in node.body if isinstance(n, (ast.Assign, ast.AnnAssign))
                                 and not (isinstance(n, ast.AnnAssign) and n.target.id.startswith("_"))]
                else:
                    assert node.returns is not None, key
                    node.body = []
                    if any(ast.unparse(d) == "overload" for d in node.decorator_list):
                        overloads.setdefault(key, []).append(node)
                        result.setdefault(key, []).append(ast.dump(node))
                        continue
                    if key in overloads:
                        assert not stub, key
                        implementation(key, overloads.pop(key), node)
                        continue
            else:
                continue
            key = prefix + name
            assert key not in result, key
            result[key] = ast.dump(node)
        assert stub or not overloads, list(overloads)
    visit(tree.body, "")
    return result

tree = ast.parse(source)
tools = set()
for call in ast.walk(tree):
    if not isinstance(call, ast.Call) or not isinstance(call.func, ast.Attribute):
        continue
    if call.func.attr in ("call", "_call") and isinstance(call.args[0], ast.Constant):
        tools.add(("simulation_" if call.func.attr == "_call" else "") + call.args[0].value)

stubs = signatures(ast.parse(Path("slew.pyi").read_bytes()), stub=True)
runtime = signatures(tree, stub=False)
assert runtime.keys() == stubs.keys(), runtime.keys() ^ stubs.keys()
for name, signature in runtime.items():
    assert signature == stubs[name], (name, signature, stubs[name])
for layer in ("PatchBuilder", "CircuitBuilder"):
    for helper in ("bit_slice", "reduction_gate", "reset_pulse", "led_bar", "hex_display", "breakpoint", "callout"):
        assert f"{layer}.add_{helper}" in runtime
    assert len(runtime[f"{layer}.disconnect_net"]) == 2
    assert len(runtime[f"{layer}.reroute_nets"]) == 3
    assert len(runtime[f"{layer}.route_nets"]) == 2
assert len(runtime["PatchBuilder.synthesize_circuit"]) == 4
assert len(runtime["CircuitBuilder.synthesize"]) == 2
assert len(runtime["Project.snapshot"]) == 3
assert len(runtime["Simulation.explain"]) == 2
assert set(typing.get_args(sdk.ExplainDetail)) == {"full", "summary"}
assert "alias" in sdk.CaptureWatch.__optional_keys__ and "alias" not in sdk.SignalTarget.__optional_keys__
assert "display_name" in sdk.EdgeSignalSummary.__required_keys__
assert sdk.MemoryView.__required_keys__ == {"target","address"}
assert sdk.SignalExplanationSummary.__optional_keys__ == {"suggested_budget","history","budget_attempts"}
assert set(typing.get_args(sdk.SnapshotDetail)) == {"full","topology","summary"}
assert set(typing.get_args(sdk.SynthesisStyle)) == {"standard","compact"}
assert "kind" in sdk.TargetDict.__optional_keys__
assert set(typing.get_args(sdk.LayoutOverlayKind)) == {
    "overlapping_components", "wire_body_collisions", "boundary_hugging_wires", "dangling_wire_ends",
    "unconnected_ports", "crossing_points", "label_overlaps", "wire_label_collisions",
}
for layer in (sdk.PatchBuilder, sdk.CircuitBuilder):
    for name in ("route_nets", "reroute_nets", "connect_net"):
        assert "forbid_dangling" in inspect.signature(getattr(layer,name)).parameters
assert sdk.RoutingPolicy.from_dict({"forbid_dangling":True}).to_dict()["forbid_dangling"]
assert set(typing.get_args(sdk.RouteQuality)) == {"legacy","tidy"}
assert set(typing.get_args(sdk.LabelPolicy)) == {"hard","soft"}
assert "quality" not in sdk.RoutingPolicy().to_dict()
routing = {"quality":"tidy","label_policy":"soft","avoid_labels":"estimated","forbid_unrelated_label_hits":True}
assert sdk.RoutingPolicy.from_dict(routing).to_dict().items() >= routing.items()
for layer in (sdk.PatchBuilder, sdk.CircuitBuilder):
    for name in ("connect_net","route_nets","connect_nets","reroute_nets"):
        assert routing.keys() <= inspect.signature(getattr(layer,name)).parameters.keys()
builder = sdk.PatchBuilder()
ports = [{"id":1,"port":0},{"id":2,"port":0}]
builder.connect_net(ports,owner=1,**routing)
builder.connect_nets(1,[{"endpoints":ports}],**routing)
builder.reroute_nets(endpoints=ports,owner=1,**routing)
assert all(op.items() >= routing.items() for op in builder.ops)
assert "world_viewport" in sdk.RenderResult.__required_keys__
assert sdk.RenderResult.__optional_keys__ == {"overlay_counts","visible_overlay_counts","omitted_overlays",
    "clipped_captions","overlay_electrical_scope","visual_inspection"}
with sdk.Client(sys.argv[1], root=Path.cwd(), wasm_cache=Path.cwd() / "cache", memory_limit_mib=256) as client:
    # Preferences are available through raw calls, independently of project guards.
    def settings(tool, **args):
        tools.add(tool)
        return client.call(tool, **args)
    config = Path("settings.json")
    version = settings("settings_catalog")["version"]
    config.write_text(json.dumps({"version": version}))
    saved = settings("settings_get", config=config)
    preview = settings("settings_patch", config=config, dry_run=True,
                       expected_sha256=saved["source_sha256"],
                       ops=[{"key": "simulation.tick_hz", "value": 0}])
    assert preview["settings"]["simulation"]["tick_hz"] == 0
    assert settings("settings_get", config=config) == saved
    assert set(sys.argv[3:]) == tools, set(sys.argv[3:]) ^ tools
    assert len(tools) == 51
    names = {kind["name"] for kind in client.call("component_catalog")["kinds"]}
    assert set(typing.get_args(sdk.BuiltinKind)) == names
    raw = client.call("component_geometry", wasm="input.wasm", tool="keyboard")
    assert raw == client.component_geometry(wasm="input.wasm", tool="keyboard")
    assert not hasattr(sdk, "SnapshotFacing") and not hasattr(sdk, "facing_key")
    assert sdk.SubcircuitPolicy().to_dict() == {"auto_subcircuits": False}
    assert sdk.RoutingPolicy(max_crossings=0).to_dict() == {
        "tunnel_policy":"never","preset":"balanced","congestion_passes":4,"max_crossings":0}

    with client.create("test.lrs", main="Top", id_seed="test") as project:
        assert project.snapshot()["circuits"][0]["name"] == "Top"
        ram=client.catalog(kind="RAM",compact=True)
        assert ram==project.catalog(kind="ram",compact=True)==client.component_catalog("RAM",compact=True)
        assert len(ram["kinds"])==1 and "font" not in ram["kinds"][0]["properties"]
        initial = project.checkpoint(label="empty")
        assert project.checkpoints()["checkpoints"][0]["checkpoint_id"] == initial["checkpoint_id"]
        try:
            project.call("component_geometry", wasm="input.wasm", tool="keyboard")
        except sdk.CliError as error:
            # The host rejects mixing the injected session with a Wasm selector.
            assert error.code == "invalid_arguments"
        else:
            raise AssertionError("accepted mixed selectors")
        with project.edit() as batch:
            source = {"plugin": "org.slew.input", "version": "1.0.0", "path": "input.wasm"}
            batch.circuit(1).add_plugin(source, "keyboard", (100, 100), label="Keys", props={"capacity": "8"})
        keyboard = project.snapshot()["circuits"][0]["components"][0]
        assert batch.result is not None
        added = batch.result["changes"][0]
        assert added["label_bounds"] == keyboard["label_bounds"]
        assert added["visual_bounds"] == keyboard["visual_bounds"]
        assert keyboard["visual_bounds"][0][1] == keyboard["label_bounds"][0][1]
        assert keyboard["label_bounds"][1][1] == keyboard["bounds"][0][1] - 8
        assert keyboard["facing"] in typing.get_args(sdk.Facing)
        assert keyboard["label"] == "Keys" and keyboard["plugin"]["properties"]["capacity"] == "8"
        refs = [{"agent_id":keyboard["agent_id"]}]
        sheet = project.snapshot("Top", detail="summary", region=((0,0),(200,200)),
            kinds=["plugin"], label_contains="KEY", neighborhood={"targets":refs,"hops":0,
            "include_tunnels":False})["circuits"][0]
        assert sheet["matched_components"] == sheet["total_components"] == 1
        compact = sheet["components"][0]
        assert compact["plugin"] == {k:keyboard["plugin"][k] for k in ("id","version","tool")}
        assert set(compact) == {"id","agent_id","kind","position","facing","bits","bounds","label","plugin"}
        topology=project.snapshot(detail="topology")["circuits"][0]["components"][0]
        assert topology==dict(compact,ports=keyboard["ports"],visual_bounds=keyboard["visual_bounds"])
        nets = project.netlist(1, components=refs, hops=0, include_bits=True)["circuits"][0]
        assert len(nets["nets"]) == nets["matched_nets"] == nets["total_nets"] > 0
        project.simulation.open()
        snapshot=project.simulation.state()
        trace=project.simulation.explain({"label":"Keys","port":"held"}, bits=[0])
        assert any(n["stop"]=="opaque_plugin" for n in trace["nodes"])
        short=project.simulation.explain({"label":"Keys","port":"held"},bits=[0],detail="summary")
        assert short["node_count"]==len(trace["nodes"]) and "nodes" not in short
        assert short["boundaries"][0]["stop"]=="opaque_plugin"
        assert project.simulation.state()==snapshot
        saved = project.save()
        project.convert("copy.lrs")
        restored = project.restore(initial["checkpoint_id"], guard={"revision":saved["revision"]})
        assert restored["dirty"] and restored["revision"] == saved["revision"] + 1
        assert project.snapshot()["circuits"][0]["components"] == []
    with client.open("copy.lrs") as project:
        assert project.check()["scope"] == "definition"
        checked = project.check(circuit="Top", detail="all", scope="hierarchy")
        assert checked["ok"] and checked["scope"] == "hierarchy"
        assert checked["boundaries"][0]["kind"] == "plugin"
        assert checked["coverage_gaps"] == [] and checked["cycles"] == []
    try:
        client.open("../outside.lrs")
    except sdk.CliError as error:
        assert error.code == "path_outside_root"
    else:
        raise AssertionError("root ignored")
"#,
        )
        .arg(BIN)
        .arg(exported["data"]["sha256"].as_str().unwrap())
        .args(wire_names::<slew_cli::Request>(None))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn frame_builder_authors_edits_and_reopens_native_annotations() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("frames.py"),
        r##"
from pathlib import Path
from slew import PatchBuilder, managed

with managed() as ctx:
    with ctx.client.create("frames.lrs") as project:
        patch = PatchBuilder().add_frame((-40, 60), alias="bus", color=(1, 2, 3))
        patch.set_property("label", "Data", target="bus")
        patch.set_property("fill_alpha", 0, target="bus")
        patch.move_component((10, 20), target="bus")
        patch.add_frame((300, 20), width=330, height=90, label="Control",
                        color="#1050ff80", font={"size": 16, "bold": True}, owner=1)
        project.patch(patch)
        a, b = project.snapshot()["circuits"][0]["components"]
        assert a["bounds"] == [[10, 20], [210, 160]] and a["label"] == "Data"
        assert a["color"] == [1, 2, 3, 255] and a["fill_alpha"] == 0
        assert b["kind"] == "Frame" and b["ports"] == [] and not b["opaque"]
        assert b["color"] == [16, 80, 255, 128] and b["fill_alpha"] == 41
        assert b["font"]["bold"] and b["font"]["size"] == 16
        assert (b["width"], b["height"]) == (330, 90)
        assert project.save()["saved"]
    assert Path(ctx.root, "frames.lrs").read_bytes().startswith(b"LRS\0\0\x03")
    with ctx.client.open("frames.lrs") as project:
        assert project.snapshot()["circuits"][0]["components"] == [a, b]
"##,
    )
    .unwrap();
    let reply = fixture.run(&["run", "frames.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn geometry_drives_placement_and_guided_routes_before_the_first_patch() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("input.wasm"),
        slew_plugin_fixtures::keyboard(),
    )
    .unwrap();
    fs::write(
        fixture.0.join("geometry.py"),
        r#"
from pathlib import Path
from slew import managed, via_x, via_y

def anchor(geometry, left, top):
    dx, dy = geometry["anchor_offset"]
    return left + dx, top + dy

def exit_guide(at, port):
    dx, dy = port["offset"]
    x, y = at[0] + dx, at[1] + dy
    return {"east": via_x(x + 30), "west": via_x(x - 30),
            "south": via_y(y + 30), "north": via_y(y - 30)}[port["side"]]

with managed() as ctx:
    client = ctx.client
    kinds = {item["name"]: item for item in client.component_catalog()["kinds"]}
    assert kinds["NOT Gate"]["addable"] and "facing" in kinds["NOT Gate"]["properties"]
    wasm = Path("input.wasm")
    tool = client.plugin_catalog(wasm)["tools"][0]
    assert client.component_catalog(wasm=wasm)["tools"][0] == tool
    keys = client.component_geometry(wasm=wasm, tool=tool["id"], properties={"capacity":"8"})
    assert keys["size"] == tool["size"] and keys["bounds"] == tool["bounds"]
    src = client.component_geometry("Pin")
    with client.create("geometry.lrs", main="Top") as project:
        assert project.component_geometry(wasm=wasm, tool=tool["id"]) == keys
        gate = project.component_geometry("NOT Gate", facing="south")
        dst = project.component_geometry("Pin", properties={"output":True, "facing":"west"})
        left = 8 + src["size"][0] + 110
        positions = [anchor(src, 8, 24), anchor(gate, left, 120),
                     anchor(dst, left + gate["size"][0] + 120, 214)]
        with project.edit() as batch:
            sheet = batch.circuit(1)
            pins = [sheet.add("Pin", positions[0], label="A"),
                    sheet.add("NOT Gate", positions[1], facing="south"),
                    sheet.add("Pin", positions[2], label="Y", output=True, facing="west")]
            for i, a, b, corner in [(0, src["ports"][0], gate["ports"][1], "hv"),
                                    (1, gate["ports"][0], dst["ports"][0], "vh")]:
                guides = [exit_guide(positions[i], a), exit_guide(positions[i+1], b)]
                sheet.connect(pins[i][a["name"]], pins[i+1][b["name"]],
                              waypoints=guides, route_mode="direct", corner=corner)
        changes = batch.result["changes"]
        for i in (0, 1):
            assert changes[i]["bounds"][1][0] < changes[i+1]["bounds"][0][0]
        assert changes[1]["ports"][1]["position"] == [160,120]
        assert changes[1]["ports"][1]["side"] == "north"
        assert changes[1]["ports"] == project.snapshot()["circuits"][0]["components"][1]["ports"]
        symbol = project.component_geometry(circuit="Top")
        assert [p["name"] for p in symbol["ports"]] == ["A","Y"]
        endpoints = [e for net in project.netlist()["circuits"][0]["nets"] for e in net["endpoints"]]
        assert any(e["routing_port"] == "in0" and e["side"] == "north" for e in endpoints)
        assert project.check()["ok"]
        sim = project.simulation
        sim.open()
        for bit in (0, 1):
            sim.set_input(bit, label="A")
            assert sim.state(["Y"])["watch"][0]["number"] == 1 - bit
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "geometry.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn layout_crossing_guides_a_replacement_wire_around_an_existing_net() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("reroute.py"),
        r#"
from slew import LayoutDiagnostics, managed, via_y

with managed() as ctx, ctx.client.create("reroute.lrs") as project:
    with project.edit() as batch:
        sheet = batch.circuit(1)
        a = sheet.add("Pin", (0, 0), label="A")
        b = sheet.add("Pin", (200, 0), label="B", facing="west", output=True)
        c = sheet.add("Pin", (100, -60), label="C", facing="south")
        d = sheet.add("Pin", (100, 60), label="D", facing="north", output=True)
        sheet.connect(a["io"], b["io"], route_mode="direct")
        sheet.connect(c["io"], d["io"], route_mode="direct")

    layout: LayoutDiagnostics = project.metrics()["circuits"][0]["layout"]
    crossing, = layout["crossing_points"]
    assert crossing["point"] == [100, 0]
    snapshot = project.snapshot()["circuits"][0]
    horizontal, = [w for w in snapshot["wires"] if w["id"] in crossing["wires"]
                   and w["from"][1] == w["to"][1]]
    pins = {part["label"]: part["id"] for part in snapshot["components"]}
    y = crossing["point"][1] - 120
    with project.edit() as batch:
        sheet = batch.circuit(1)
        batch.patch.remove_wire(owner=1, target=horizontal["id"])
        sheet.connect(sheet.component(pins["A"])["io"], sheet.component(pins["B"])["io"],
                      waypoints=[via_y(y)], route_mode="direct")

    after = project.metrics()["circuits"][0]["layout"]
    assert after["crossing_points"] == after["overlapping_components"] == []
    assert after["wire_body_collisions"] == after["dangling_wire_ends"] == after["unconnected_ports"] == []
    assert any(w["from"][1] == w["to"][1] == y for w in project.snapshot()["circuits"][0]["wires"])
    assert project.check()["ok"]
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "reroute.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn guided_connections_and_raw_polylines_match_an_independent_sheet() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("guides.py"),
        r#"
from slew import NetSpec, RoutingPolicy, ViaX, ViaY, Waypoint, managed, via_x, via_y

def pins(circuit, row):
    y = row * 200
    a = circuit.add("Pin", (0, y), label=f"A{row}")
    b = circuit.add("Pin", (300, y + 80), label=f"Y{row}", output=True, facing="west")
    return [a[0], b[0]]

with managed() as ctx, ctx.client.create("guides.lrs", main="Top") as project:
    with project.edit() as batch:
        top = batch.circuit(1)
        ref = batch.add_circuit("Reference")
        for row in range(7):
            pins(ref, row)
            ref.add_raw_polyline([(0, row * 200), (300, row * 200 + 80)],corner="hv",split=True)
        assert batch.patch.ops[-2]["to"] == (300, 1200)
        ports = [pins(top, row) for row in range(7)]
        stops: list[Waypoint] = [via_x(80), via_y(40), (200, 60)]
        assert stops[:2] == [ViaX(80), ViaY(40)]
        top.connect(*ports[0], waypoints=stops, route_mode="guided", corner="hv")
        assert batch.patch.ops[-1]["waypoints"] == ({"x":80}, {"y":40}, (200,60))
        top.connect(*ports[1], waypoints=[[120, 240]], route_mode="direct", corner="vh")
        top.route_nets([
            NetSpec(ports[3]),
            NetSpec(ports[2], waypoints=[via_x(100)], route_mode="direct", corner="hv"),
        ], RoutingPolicy(tunnel_policy="auto", max_wire_span=200))
        index = len(batch.patch.ops) - 1
        auto, fixed = batch.patch.ops[index]["nets"]
        assert set(auto) == {"endpoints"}
        assert fixed["waypoints"] == ({"x":100},) and fixed["corner"] == "hv"
        assert fixed["route_mode"] == "direct"

        count = len(batch.patch.ops)
        for points, corner in [([], "hv"), ([(0,0)], "vh"), ([(0,0),(10,10)], "auto")]:
            try:
                top.add_polyline(points, corner=corner)
            except ValueError:
                pass
            else:
                raise AssertionError("Invalid polyline accepted")
        assert len(batch.patch.ops) == count
        top.add_raw_wire((0, 800), (50, 800))
        top.add_raw_polyline([(50, 800), (180, 850), (300, 880)], corner="vh",split=True)
        assert len(batch.patch.ops) == count + 5
        assert batch.patch.ops[count + 1]["to"] == (50, 850)
        batch.patch.connect_ports({"label":"A5", "port":0}, {"label":"Y5", "port":0},
                                  waypoints=[via_y(1040)], route_mode="direct")
        top.connect_net(ports[6], waypoints=[(120, 1240)])
        assert "route_mode" not in batch.patch.ops[-1] and "corner" not in batch.patch.ops[-1]

    changes = batch.result["changes"]
    assert changes[index - 1]["wires"][0]["to"] == [0, 240]
    assert changes[index]["nets"][1]["name"] is None
    assert changes[index]["nets"][1]["mode"] == "wire"
    assert changes[index]["nets"][0]["mode"] == "tunnel"
    assert project.check()["ok"]
    project.save()
    sim = project.simulation
    sim.open()
    for row in range(7):
        sim.set_input(row % 2, label=f"A{row}")
    state = sim.state([f"Y{i}" for i in range(7)])
    assert [v["number"] for v in state["watch"]] == [i % 2 for i in range(7)]
    proof = sim.equivalence("Top", "Reference")
    assert proof["equivalent"] and proof["proof"] == "exhaustive"
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "guides.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn trunk_fanouts_simulate_and_match_an_automatically_routed_reference() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("trunks.py"),
        r#"
from slew import NetSpec, RoutingPolicy, Trunk, managed, via_x, via_y

def banks(sheet):
    fanouts, outputs = [], []
    for name, row, locations in [
        ("A", 0, [(140,140), (300,140), (460,140)]),
        ("B", 360, [(240,420), (240,520), (240,620)]),
        ("C", 760, [(300,820), (300,940), (300,1060)]),
    ]:
        source = sheet.add("Pin", (0, row), label=name)
        ports = [source["io"]]
        for i, (x, y) in enumerate(locations):
            gate = sheet.add("NOT Gate", (x,y))
            output = sheet.add("Pin", (x+80,y), label=f"{name}{i}", output=True, facing="west")
            ports.append(gate["in0"])
            outputs.append([gate["out"], output["io"]])
        fanouts.append(ports)
    return fanouts, outputs

with managed() as ctx, ctx.client.create("trunks.lrs", main="Top") as project:
    with project.edit() as batch:
        top = batch.circuit(1)
        ref = batch.add_circuit("Reference")
        fanouts, outputs = banks(ref)
        ref.route_nets(fanouts + outputs)
        (a,b,c), outputs = banks(top)
        top.connect_net(a, trunk=via_y(40))
        assert batch.patch.ops[-1]["trunk"] == {"y":40}
        top.connect(*outputs[0], trunk=[(160,140),(200,140)], route_mode="direct")
        spine: Trunk = [(80,760), [80,900], (120,900), (120,1080)]
        top.connect_net(c, trunk=spine, corner="vh")
        assert batch.patch.ops[-1]["trunk"] == tuple(map(tuple,spine))
        top.route_nets([
            outputs[1], NetSpec(b, trunk=via_x(100), route_mode="direct"),
            *outputs[2:],
        ], RoutingPolicy(tunnel_policy="auto", max_wire_span=100))
        auto, fixed, *_ = batch.patch.ops[-1]["nets"]
        assert set(auto) == {"endpoints"} and fixed["trunk"] == {"x":100}

    changes = batch.result["changes"]
    assert changes[-4]["trunk"] == {"y":40}
    assert changes[-3]["trunk"] == [[160,140],[200,140]]
    assert changes[-1]["nets"][1]["mode"] == "wire"
    assert project.check()["ok"]
    metrics = project.metrics(1)["circuits"][0]
    assert metrics["tunnels"] == metrics["wire_crossings"] == 0
    assert metrics["multi_endpoint_nets"] == 12
    assert [n["fanout"] for n in metrics["top_longest_nets"][:3]] == [4,4,4]
    project.save()
    sim = project.simulation
    sim.open()
    for label, value in zip("ABC", [0,1,0]):
        sim.set_input(value, label=label)
    state = sim.state([f"{name}{i}" for name in "ABC" for i in range(3)])
    assert [v["number"] for v in state["watch"]] == [1,1,1,0,0,0,1,1,1]
    proof = sim.equivalence("Top", "Reference")
    assert proof["equivalent"] and proof["proof"] == "exhaustive"
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "trunks.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn supervised_script_routes_saves_simulates_and_rejects_bad_auth() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("managed.py"),
        r#"
import json, os, socket, sys
from pathlib import Path
import slew as sdk

with sdk.managed() as ctx:
    assert ctx.root == Path(__file__).parent
    policy = sdk.AuthoringPolicy(sdk.RoutingPolicy(tunnel_policy="auto"))
    assert sys.argv[1:] == ["--hello", "two words"]
    host, port = os.environ["SLEW_CLI_ADDR"].split(":")
    with socket.create_connection((host, int(port)), timeout=2) as sock:
        sock.sendall(b'{"auth":"bad"}\n{"protocol":2,"tool":"component_catalog","arguments":{}}\n')
        try:
            assert sock.recv(1) == b""
        except ConnectionResetError:
            pass
    with ctx.client.create("board.lrs", main="Top", id_seed="board") as project:
        patch = (sdk.PatchBuilder(policy=policy)
                 .add_component("Pin", (0, 0), alias="a", properties={"label":"A"})
                 .add_component("Pin", (200, 0), alias="b",
                                properties={"label":"B","output":True,"facing":"west"})
                 .connect_ports({"alias":"a","port":"io"}, {"alias":"b","port":"io"}))
        assert patch.ops[-1]["policy"]["tunnel_policy"] == "auto"
        assert set(patch.ops[-1]) == {"op", "circuit", "from", "to", "policy"}
        assert project.patch(patch, dry_run=True)["changes"] == project.patch(patch)["changes"]
        assert project.check()["summary"]["errors"] == 0
        assert project.save()["saved"]
        sim = project.simulation
        sim.open()
        sim.set_input(label="A", value=1)
        assert sim.state(watch=["B"])["watch"][0]["number"] == 1
        checkpoint = sim.checkpoint()["checkpoint_id"]
        with sim.fork(checkpoint) as fork:
            fork.simulation.set_input(label="A", value=0)
            assert fork.simulation.state(watch=["B"])["watch"][0]["number"] == 0
        sim.restore(checkpoint)
        assert sim.state(watch=["B"])["watch"][0]["number"] == 1
    try:
        ctx.client.open("../outside.lrs")
    except sdk.CliError as error:
        assert error.code == "path_outside_root"
    else:
        raise AssertionError("root ignored")
print(Path(sdk.__file__).parent)
"#,
    )
    .unwrap();
    let reply = fixture.run(&[
        "--memory-limit-mib",
        "256",
        "run",
        "managed.py",
        "--timeout",
        "10",
        "--",
        "--hello",
        "two words",
    ]);
    assert_eq!(reply["ok"], true, "{reply}");
    let data = &reply["data"];
    assert_eq!(data["exit_code"], 0);
    assert_eq!(data["requests_served"], 17);
    assert!(data.get("policy").is_none() && data.get("output").is_none());
    assert_eq!(data["stderr"], "");
    let temp = PathBuf::from(data["stdout"].as_str().unwrap().trim());
    assert!(temp.is_absolute() && !temp.exists());
    assert!(
        fs::read(fixture.0.join("board.lrs"))
            .unwrap()
            .starts_with(b"LRS\0")
    );
}

#[test]
fn script_options_validate_before_launch_and_contain_host_paths() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("run.py"),
        "raise AssertionError('unexpected launch')",
    )
    .unwrap();
    let run = |flags: &[&str]| fixture.run(&[&["run", "run.py"][..], flags].concat());
    for args in [
        &["--timeout", "0"][..],
        &["--timeout", "3601"],
        &["--output", "board.lrs"],
        &["--tunnel-policy", "auto"],
        &["--routing-preset", "compact"],
        &["--max-wire-span", "100"],
        &["--max-crossings", "1"],
        &["--max-fanout-direct", "2"],
        &["--congestion-passes", "1"],
        &["--auto-subcircuits"],
        &["--max-components-per-sheet", "16"],
        &["--max-external-ports", "2"],
        &["--policy-json", "{}"],
        &["--policy-file", "policy.json"],
    ] {
        assert_eq!(run(args)["error"]["code"], "invalid_arguments", "{args:?}");
    }
    for args in [
        &["run", "../outside.py"][..],
        &["python", "init", "../outside", "--force"],
        &["python", "sdk", "--output", "../outside.py"],
        &["python", "stubs", "--output", "../outside.pyi"],
        &["python", "api-index", "--output", "../outside.md"],
    ] {
        assert_eq!(
            fixture.run(args)["error"]["code"],
            "path_outside_root",
            "{args:?}"
        );
    }
    assert_eq!(
        run(&[
            "--python",
            fixture.0.join("missing-python").to_str().unwrap()
        ])["error"]["code"],
        "python_unavailable"
    );
}

#[test]
fn child_failure_captures_bounded_output_and_reports_exit_status() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("run.py"),
        r#"
import sys
print("start" + "x" * 200000)
print("failure" + "y" * 200000, file=sys.stderr)
sys.exit(7)
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "run.py", "--timeout", "10"]);
    assert_eq!(reply["error"]["code"], "script_failed", "{reply}");
    let details = &reply["error"]["details"];
    assert_eq!(details["exit_code"], 7);
    for (key, prefix) in [("stdout", "start"), ("stderr", "failure")] {
        let text = details[key].as_str().unwrap();
        assert!(text.starts_with(prefix));
        assert_eq!(text.len(), 65536);
        assert_eq!(details[format!("{key}_truncated")], true);
    }
}

#[test]
fn timeout_reaps_the_interpreter_and_removes_the_private_sdk() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("run.py"),
        r#"
import os, time, slew
from pathlib import Path
ctx = slew.connect()
print(os.getpid())
print(Path(slew.__file__).parent)
time.sleep(30)
"#,
    )
    .unwrap();
    let start = std::time::Instant::now();
    let reply = fixture.run(&["run", "run.py", "--timeout", "1"]);
    assert_eq!(reply["error"]["code"], "script_timeout", "{reply}");
    assert!(start.elapsed().as_secs() < 10);
    let mut output = reply["error"]["details"]["stdout"]
        .as_str()
        .unwrap()
        .lines();
    let _pid: u32 = output.next().unwrap().parse().unwrap();
    #[cfg(target_os = "linux")]
    assert!(!PathBuf::from(format!("/proc/{_pid}")).exists());
    assert!(!PathBuf::from(output.next().unwrap()).exists());
}

#[test]
fn managed_policy_routes_partitions_measures_and_runs_stable() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("batch.py"),
        r#"
import slew as sdk

with sdk.managed() as ctx, ctx.client.create("batch.lrs") as project:
    policy = sdk.AuthoringPolicy(sdk.RoutingPolicy(tunnel_policy="auto"),
                                 sdk.SubcircuitPolicy(auto_subcircuits=True))
    patch = (sdk.PatchBuilder(policy=policy)
        .add_component("Pin", (0,0), alias="a", properties={"label":"A"})
        .add_component("NOT Gate", (200,0), alias="first")
        .add_component("NOT Gate", (400,0), alias="last")
        .add_component("Pin", (2500,0), alias="b",
                       properties={"label":"B","output":True,"facing":"west"})
        .layout_circuit(1, [
            [{"alias":"a","port":0},{"alias":"first","port":"in0"}],
            [{"alias":"first","port":0},{"alias":"last","port":"in0"}],
            [{"alias":"last","port":0},{"label":"B","port":0}],
        ], pinned=[{"alias":"b"}], origin=(80,80), column_gap=150)
        .route_nets(1, [
            {"endpoints":[{"alias":"a","port":0},{"alias":"first","port":"in0"}]},
            {"endpoints":[{"alias":"first","port":0},{"alias":"last","port":"in0"}]},
            {"endpoints":[{"alias":"last","port":0},{"alias":"b","port":0}], "name":"done","name_mode":"automatic"},
        ])
        .auto_partition(1,appearance={},eligibility={"exclude_kinds":["Probe"]}))
    review=project.plan(patch.pop_plan(),after=patch)
    assert review["proposal"]["limits"]=={"max_components_per_sheet":128,"max_external_ports":32}
    patch.append(review["resolved_op"])
    changes = project.patch(patch)["changes"]
    assert changes[-3]["moved_components"] == 3
    assert changes[-2]["summary"]["routed_tunnel"] == 1
    assert changes[-1]["extracted"][0]["name"] == "Block_1"
    assert project.metrics()["totals"]["circuits"] == 2
    assert project.metrics(1)["totals"]["tunnels"] >= 2
    assert project.check()["summary"]["errors"] == 0
    sim = project.simulation
    sim.open()
    for value in [0, 1]:
        sim.set_input(label="A", value=value)
        assert sim.state(watch=["B"])["watch"][0]["number"] == value
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "batch.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn python_exports_and_workspace_respect_root_and_overwrite_policy() {
    let fixture = Fixture::new();
    let init = ["python", "init", "work/demo"];
    let dir = fixture.0.join("work/demo");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("circuit.py"), "local edits").unwrap();
    assert_eq!(fixture.run(&init)["error"]["code"], "conflict");
    assert!(!dir.join("pyrightconfig.json").exists());
    assert!(!dir.join("typings/slew.pyi").exists());
    assert_eq!(
        fs::read_to_string(dir.join("circuit.py")).unwrap(),
        "local edits"
    );

    let reply = fixture.run(&["python", "init", "work/demo", "--force"]);
    let files = reply["data"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    for file in files {
        let path = PathBuf::from(file["path"].as_str().unwrap());
        assert!(path.starts_with(&dir));
        assert_eq!(file["sha256"].as_str().unwrap().len(), 64);
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(dir.join("pyrightconfig.json")).unwrap())
            .unwrap(),
        serde_json::json!({"stubPath":"typings","typeCheckingMode":"standard"})
    );
    let starter = fixture.run(&["run", "work/demo/circuit.py"]);
    assert_eq!(starter["ok"], true, "{starter}");
    assert!(
        starter["data"]["stdout"]
            .as_str()
            .unwrap()
            .lines()
            .take(2)
            .eq(["A=0, Y=1", "A=1, Y=0"])
    );
    assert!(dir.join("inverter.lrs").is_file());

    for (command, filename) in [
        ("stubs", "slew.pyi"),
        ("sdk", "slew.py"),
        ("api-index", "slew-api-index.md"),
    ] {
        let args = ["python", command, "--output", "work/demo"];
        let target = dir.join(filename);
        let result = fixture.run(&args);
        assert_eq!(result["data"]["path"], target.to_str().unwrap());
        if command == "stubs" {
            assert_eq!(result["data"]["sha256"], files[0]["sha256"]);
        }
        fs::write(&target, "local edits").unwrap();
        assert_eq!(fixture.run(&args)["error"]["code"], "conflict");
        assert_eq!(fs::read_to_string(&target).unwrap(), "local edits");
        let forced = fixture.run(&[&args[..], &["--force"]].concat());
        assert_eq!(forced["data"], result["data"]);
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            raw(&["python", command])
        );
    }
}

#[cfg(unix)]
#[test]
fn python_force_rejects_symlink_escapes_before_publishing() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let outside = Fixture::new();
    symlink(&outside.0, fixture.0.join("typings")).unwrap();
    for args in [
        &["python", "init", ".", "--force"][..],
        &["python", "init", "typings/new/dir", "--force"],
        &["python", "stubs", "--output", "typings", "--force"],
        &["python", "api-index", "--output", "typings", "--force"],
    ] {
        assert_eq!(fixture.run(args)["error"]["code"], "path_outside_root");
    }
    assert_eq!(fs::read_dir(&outside.0).unwrap().count(), 0);
    assert!(!fixture.0.join("circuit.py").exists());
}

#[test]
fn python_api_index_matches_slew_stubs_and_stays_compact() {
    let index = raw(&["python", "api-index"]);
    let stubs = raw(&["python", "stubs"]);
    let stub_lines: Vec<&str> = stubs.lines().collect();
    let index_lines: Vec<&str> = index.lines().collect();

    assert!(index.starts_with("# Slew Python SDK API Index\n"));
    assert!(
        index_lines.len() <= 260,
        "expected compact api-index (<=260 lines), got {}",
        index_lines.len()
    );
    assert!(index.contains("## Entry Points & Helpers"));
    assert!(index.contains("## Core Classes"));
    assert!(index.contains("## Protocol Types & Payload Schemas"));

    // Core API classes appear near the top of slew.pyi, well before TypedDict schemas.
    let schema_line = stub_lines
        .iter()
        .position(|line| line.trim() == "# === Protocol Types and Payload Schemas ===")
        .expect("schema marker in slew.pyi")
        + 1;
    assert!(index.contains(&format!("Starts at `slew.pyi` L{schema_line}")));
    for symbol in [
        "managed",
        "connect",
        "Client",
        "Project",
        "Simulation",
        "EditBatch",
        "PatchBuilder",
        "CircuitBuilder",
        "NetDomain",
        "ByteLaneRam",
        "step",
        "RoutingPolicy",
        "LayoutConfig",
        "color_rgba",
        "snap_point",
        "keyboard_text",
        "net_id",
    ] {
        assert!(
            index.contains(&format!("`{symbol}`")) || index.contains(&format!("`{symbol}(")),
            "missing {symbol} in api-index"
        );
    }

    for (class, methods) in [
        (
            "Client",
            &["library_catalog", "bundle_inspect", "import_bundle"][..],
        ),
        (
            "Project",
            &[
                "library_catalog",
                "add_library",
                "check_library_updates",
                "update_library",
                "detach_library",
                "export_bundle",
            ],
        ),
        ("PatchBuilder", &["set_circuit_visibility", "add_frame"]),
        ("CircuitBuilder", &["set_visibility"]),
    ] {
        let section = index
            .split_once(&format!("### `{class}`"))
            .unwrap()
            .1
            .split("### ")
            .next()
            .unwrap();
        for method in methods {
            assert!(
                section.contains(&format!("`{method}(")),
                "missing {class}.{method}"
            );
        }
    }

    // Verify every cited class line number in api-index resolves to that exact class in slew.pyi.
    for line in &index_lines {
        if let Some(rest) = line.strip_prefix("### `")
            && let Some((name, after)) = rest.split_once("` (L")
            && let Some((start, _)) = after.split_once("-L")
        {
            let line_no: usize = start.parse().expect("numeric class line");
            assert!(
                line_no < schema_line,
                "core class {name} at L{line_no} should precede schema section L{schema_line}"
            );
            assert!(
                stub_lines[line_no - 1].starts_with(&format!("class {name}")),
                "L{line_no} does not declare class {name}: {}",
                stub_lines[line_no - 1]
            );
        }
    }
}

#[test]
fn w4_sdk_distinguishes_omitted_ports_and_materializes_mixed_defaults() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("materialize.py"),
        r#"
import slew as s
with s.managed() as ctx, ctx.client.create("symbol.lrs") as p:
    with p.edit() as batch:
        sheet = batch.circuit(1)
        sheet.add("Pin", (0, 0))
        sheet.add("Pin", (40, 0), facing="south")
    default = p.snapshot()["circuits"][0]["appearance"]
    assert all(not port["requires_replacement"] for port in default["ports"])
    patch = s.PatchBuilder()
    sheet = s.CircuitBuilder(patch, 1)
    sheet.update_appearance(bindings=[s.AppearancePort(sheet.component(1), position=(90, 110))],
                            materialize_default=True)
    assert patch.ops[0]["materialize_default"]
    result = p.patch(patch)["changes"][0]
    assert result["materialized_default"] and result["default_appearance"] == default
    assert result["slots"][1]["drawing"] == default["ports"][1]["editable_drawing"]
    assert result["slots"][0]["drawing"] == [90, 110]
    patch = s.PatchBuilder()
    sheet = s.CircuitBuilder(patch, 1)
    sheet.set_appearance(replace_artwork=True, ports=[])
    try: p.patch(patch)
    except s.CliError as e: assert e.details["missing_pins"] == [1, 2]
    else: raise AssertionError("Explicit empty port list accepted")
    patch.pop_plan()
    sheet.set_appearance(replace_artwork=True)
    assert "ports" not in patch.ops[0]
    generated = p.patch(patch)["changes"][0]
    assert generated["generated_pins"] == [1, 2] and not generated["require_all_pins"]
    assert not generated["materialized_default"]
    with p.edit() as batch:
        batch.circuit(1).reset_appearance()
    assert p.snapshot()["circuits"][0]["appearance"] == default
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "materialize.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn w4_sdk_replays_an_explicit_recipe_and_extends_bindings_in_place() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("extend.py"),
        r#"
from slew import AppearancePort, CircuitAppearanceSnapshot, PatchBuilder, managed

with managed() as ctx, ctx.client.create("extend.lrs", main="Top") as project:
    with project.edit() as batch:
        child = batch.add_circuit("Child")
        a = child.add("Pin", (0, 0), label="A")
        gate = child.add("AND Gate", (200, 0), props={"inputs": 2})
        y = child.add("Pin", (360, 0), label="Y", output=True, facing="west")
        child.connect(a[0], gate["in0"])
        child.connect(gate["out"], y[0])
        child.set_appearance(
            width=160, height=120, title="Both", fill=(225, 240, 255),
            stroke=(21, 45, 63), pin_labels=True,
            ports=[AppearancePort(a, "west", 20), AppearancePort(y, "east", 60)],
        )

    created = batch.result["changes"][-1]
    assert created["op"] == "set_appearance"
    recipe = created["recipe"]
    assert recipe["title"] == "Both" and recipe["require_all_pins"]
    circuit = project.snapshot("Child", fields=["artwork", "components", "interface_bounds"])["circuits"][0]
    symbol: CircuitAppearanceSnapshot = circuit["appearance"]
    assert symbol["kind"] == "custom" and "title" not in symbol and "recipe" not in symbol
    assert symbol["local_bounds"] == circuit["interface_bounds"] == [[0, 0], [160, 120]]
    replay = PatchBuilder(circuit["id"]).set_appearance(**recipe, replace_artwork=True)
    plan = project.plan(replay.pop_plan())
    assert plan["proposal"]["recipe"] == recipe
    assert plan["proposal"]["slots"] == symbol["ports"]
    assert not project.patch(PatchBuilder(circuit["id"]).set_appearance(**recipe, replace_artwork=True))["changed"]
    gate_id = next(c["id"] for c in circuit["components"] if c["kind"] == "AND Gate")
    with project.edit() as batch:
        child = batch.circuit(circuit["id"])
        b = child.add("Pin", (0, 100), label="B")
        child.connect(b[0], child.component(gate_id)["in1"])
        child.update_appearance(bindings=[AppearancePort(b, position=(0, 100))])
        top = batch.circuit(1)
        sub = top.add_subcircuit(child, (180, 60))
        for name, y_pos in [("A", 80), ("B", 160)]:
            src = top.add("Pin", (40, y_pos), label=name)
            top.connect(src[0], sub[name])
        dst = top.add("Pin", (480, 120), label="Y", output=True, facing="west")
        top.connect(sub["Y"], dst[0])

    updated = project.snapshot("Child", fields=["artwork"])["circuits"][0]["appearance"]
    assert updated["ports"][:-1] == symbol["ports"]
    assert updated["ports"][-1]["drawing"] == [0, 100]
    assert updated["artwork"] == symbol["artwork"]
    assert updated["shape_count"] == symbol["shape_count"]
    assert project.check()["ok"]
    assert project.metrics()["totals"]["overlapping_components"] == 0
    sim = project.simulation
    sim.open()
    for a_bit, b_bit in [(0, 0), (0, 1), (1, 1), (1, 0)]:
        sim.set_input(a_bit, label="A")
        sim.set_input(b_bit, label="B")
        assert sim.state(["Y"])["watch"][0]["number"] == a_bit & b_bit
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "extend.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn typed_edit_batches_build_and_verify_a_hierarchy_atomically() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("typed.py"),
        r#"
import slew as sdk

with sdk.managed() as ctx, ctx.client.create("logic.lrs", main="Top", id_seed="logic") as project:
    with project.edit(dry_run=True) as preview:
        preview.circuit(1).add("Constant", (0, 0), value=0, props={"value": 1})
    assert preview.result["dry_run"] and preview.result["changes"][0]["properties"]["value"] == 0

    try:
        with project.edit() as invalid:
            bad = invalid.add_circuit("Discard")
            invalid.circuit(1).connect(bad.add("Pin", (0, 0))[0], bad.component(1)[0])
    except ValueError:
        assert invalid.result is None
    else:
        raise AssertionError("accepted a foreign reference")
    try:
        with project.edit() as broken:
            broken.add_circuit("Discard")
            broken.circuit(1).add("Pin", (0, 0), bits=0)
    except sdk.CliError as error:
        assert error.details["op_index"] == 1 and broken.result is None
    else:
        raise AssertionError("expected an invalid width")
    assert project.metrics()["totals"]["circuits"] == 1
    assert not project.snapshot()["circuits"][0]["components"]

    policy = sdk.AuthoringPolicy(
        sdk.RoutingPolicy(tunnel_policy="auto"),
        sdk.SubcircuitPolicy(max_components_per_sheet=32, max_external_ports=4),
    )
    with project.edit(policy=policy) as batch:
        child = batch.add_circuit("Buffer", alias="buf")
        a = child.add("Pin", at=(0, 0), label="A")
        first = child.add("NOT Gate", (200, 0))
        last = child.add("NOT Gate", (400, 0))
        b = child.add("Pin", (700, 80), label="B", output=True, facing="west")
        nets = [
            sdk.NetSpec([a["io"], first["in0"]], style="wire"),
            [first["out"], last["in0"]],
            [last[0], b[0]],
        ]
        child.layout(nets, pinned=[b], config=sdk.LayoutConfig(origin=(80, 80), column_gap=150))
        child.route_nets(nets, policy=sdk.RoutingPolicy(tunnel_policy="never"))
        child.set_appearance(width=100, height=60, title="Buffer", fill=(255,255,255),
                             stroke=(0,0,0), pin_labels=True,
                             ports=[sdk.AppearancePort(a, "west", 30),
                                    sdk.AppearancePort(b, position=(100, 30))])
        child.partition([sdk.PartitionGroup("Pair", [first, last], appearance={})], policy=policy)
        top = batch.circuit(1)
        src = top.add("Pin", (40, 80), label="A", alias="src")
        sub = top.add_subcircuit(batch.circuit("buf"), (180, 50), label="U")
        dst = top.add("Pin", (440, 80), label="B", facing="west", output=True)
        lamp = top.add("LED", (440, 160))
        top.connect(src[0], sub["A"])
        top.connect_net([sub["B"], dst[0], lamp["in"]])

    changes = batch.result["changes"]
    assert len(changes) == 15 and changes[5]["moved_components"] == 3
    assert changes[6]["summary"]["routed_wire"] == 3
    assert changes[8]["extracted"][0]["name"] == "Pair"
    assert project.check()["ok"]
    assert project.metrics()["totals"]["circuits"] == 3
    assert project.netlist(1)["circuits"][0]["subcircuits"][0]["target_circuit_name"] == "Buffer"
    assert project.save()["saved"]
    sim = project.simulation
    sim.open()
    sim.set_input(1, label="A")
    assert sim.state(["B"])["watch"][0]["number"] == 1
    assert sim.truth_table("Buffer")["rows"][0]["outputs"]["B"]["number"] == 0
    assert sim.equivalence("Top", "Buffer")["equivalent"]
    assert sim.batch([{"steps":[{"assert":{"target":"B","op":"eq","value":0}}]}])["passed"]
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "typed.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["data"]["requests_served"], 17);
}

#[test]
fn render_cli_accepts_structured_focus_and_overlays() {
    let fixture = Fixture::new();
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs"),
        fixture.0.join("counter.lrs"),
    )
    .unwrap();
    let render = [
        "render",
        "counter.lrs",
        "--output",
        "crop.png",
        "--zoom",
        "150",
        "--padding",
        "0",
    ];
    let reply = fixture.run(
        &[
            &render[..],
            &[
                "--focus",
                r#"{"region":[[-20,0],[100,80]]}"#,
                "--overlays",
                r#"{"highlight_boxes":[{"bounds":[[0,10],[70,60]],"label":"bus"}]}"#,
            ],
        ]
        .concat(),
    );
    let result = &reply["data"];
    assert_eq!(
        result["world_viewport"],
        serde_json::json!([[-20., 0.], [100., 80.]]),
        "{reply}"
    );
    assert_eq!(result["width"], 180);
    assert_eq!(result["height"], 120);
    assert_eq!(result["overlay_counts"]["total"], 1);
    assert!(
        fs::read(fixture.0.join("crop.png"))
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    for bad in [
        ["--focus", r#"{"diagnostics":true,"diagnostics":false}"#],
        ["--overlays", "null"],
        ["--focus", "[]"],
    ] {
        let reply = fixture.run(&[&render[..], &bad].concat());
        assert_eq!(reply["error"]["code"], "invalid_arguments", "{reply}");
    }
}

#[test]
fn render_unsaved_instance_and_live_ticks_without_mutating_the_session() {
    let fixture = Fixture::new();
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs"),
        fixture.0.join("counter.lrs"),
    )
    .unwrap();
    fs::write(
        fixture.0.join("render.py"),
        r#"
from hashlib import sha256
from pathlib import Path
import slew as sdk

with sdk.managed() as ctx:
    with ctx.client.create("unsaved.lrs") as project:
        with project.edit() as batch:
            child = batch.add_circuit("Child")
            child.add("Pin", (100, 50), label="Test")
            batch.circuit(1).add_subcircuit(child, (100, 100), label="U")
        static = project.render("static.png", circuit="Child", width=301, height=201)
        assert not static["simulated"] and static["circuit_name"] == "Child"
        assert (static["width"], static["height"]) == (301, 201)
        project.simulation.open()
        live = project.render("child.png", instance_path=["U"], viewport=(0, 0, 175, 120), scale=2)
        assert live["simulated"] and live["circuit_id"] == static["circuit_id"]
        assert (live["width"], live["height"]) == (350, 240)
        assert live["world_viewport"] == [[0,0],[175,120]]
        assert "overlay_counts" not in live and "visual_inspection" not in live
        inspected = project.render("inspected.png", instance_path=["U"], show_values=False,
            inspect_visuals=True, overlays={"electrical":True, "electrical_scope":"hierarchy"})
        assert inspected["overlay_electrical_scope"] == "hierarchy"
        assert set(inspected["visual_inspection"]) == sdk.VisualInspection.__required_keys__
        assert set(project.check()["tri_state_summary"]) == sdk.TriStateSummary.__required_keys__
        part = project.snapshot("Child")["circuits"][0]["components"][0]
        endpoint = {"agent_id":part["agent_id"], "port":"io"}
        focused = project.render("focused.png", instance_path=["U"], padding=0, zoom=2,
            focus={"diagnostics":True}, overlays={"highlight_nets":[endpoint]})
        assert focused["simulated"] and focused["ticks"] == live["ticks"]
        assert focused["world_viewport"] == [[94,44],[106,56]]
        assert set(focused["overlay_counts"]) == sdk.OverlayCounts.__required_keys__
        assert focused["visible_overlay_counts"]==focused["overlay_counts"]
        assert focused["omitted_overlays"]==focused["clipped_captions"]==0
        assert focused["overlay_counts"]["highlight_nets"] == focused["overlay_counts"]["total"] == 1
        assert not (ctx.root / "unsaved.lrs").exists()
    with ctx.client.open("counter.lrs") as project:
        sim = project.simulation
        sim.open()
        sim.run(6)
        before = sim.state()
        live = project.render("counter.png")
        assert sim.state() == before
        assert live["ticks"] == 6 and live["simulated"]
        png = Path(live["path"]).read_bytes()
        assert png.startswith(b"\x89PNG") and len(png) == live["bytes"]
        assert sha256(png).hexdigest() == live["sha256"]
        static = project.render("static.png", include_simulation=False, force=True)
        assert static["sha256"] != live["sha256"] and not static["simulated"]
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "render.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
    let render = [
        "render",
        "counter.lrs",
        "--ticks",
        "6",
        "--output",
        "counter.png",
    ];
    assert_eq!(fixture.run(&render)["error"]["code"], "conflict");
    let original = fs::read(fixture.0.join("counter.png")).unwrap();
    let forced = fixture.run(&[&render[..], &["--force"]].concat());
    assert_eq!(forced["data"]["ticks"], 6, "{forced}");
    assert_eq!(fs::read(fixture.0.join("counter.png")).unwrap(), original);
}

#[test]
fn w3_policy_and_typed_edits_round_trip_through_managed_sdk() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("input.wasm"),
        slew_plugin_fixtures::keyboard(),
    )
    .unwrap();
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs"),
        fixture.0.join("counter.lrs"),
    )
    .unwrap();
    fs::write(fixture.0.join("policy.py"),r#"
import typing
import slew as s

for mode in ("blocked","auto"):
    policy=s.AuthoringPolicy(s.RoutingPolicy(tunnel_policy=mode))
    low=s.PatchBuilder(policy=policy)
    high=s.PatchBuilder(policy=policy)
    sheet=s.CircuitBuilder(high,1)
    a,b=sheet.component(1),sheet.component(2)
    ep=[{"id":1,"port":0},{"id":2,"port":0}]
    policy.routing.tunnel_policy="never"
    low.connect_net(ep,style="auto").route_nets(1,[{"endpoints":ep}]).extract_subcircuit("Part",[{"id":1}],alias="part",appearance={"kind":"default"}).auto_partition(1,appearance={})
    sheet.connect_net([a[0],b[0]])
    sheet.route_nets([[a[0],b[0]]])
    sheet.extract("Part",[a],alias="part",appearance={"kind":"default"})
    sheet.partition(appearance={})
    assert low.ops==high.ops,(low.ops,high.ops)
    first,batch,cut,auto=low.ops
    assert first["policy"]==batch["policy"]==cut["policy"]==auto["policy"]["routing"]
    assert first["policy"]["tunnel_policy"]==mode
    replacement={"preset":"compact"}
    sheet.connect(a[0],b[0],policy=replacement)
    sheet.partition(policy={"routing":replacement},appearance={})
    sheet.route_nets([[a[0],b[0]]],policy=replacement)
    replacement["tunnel_policy"]="never"
    assert high.ops[-3]["policy"]==high.ops[-2]["policy"]["routing"]==high.ops[-1]["policy"]=={"preset":"compact"}
    assert not hasattr(high,"fallback")
    sheet.connect(a[0],b[0])
    assert high.ops[-1]["policy"]["tunnel_policy"]==mode

assert all(len(cls.__required_keys__)==1 for cls in typing.get_args(s.TestStep))
assert "ticks" in s.RunStep.__required_keys__
assert all("op" in cls.__required_keys__ for cls in typing.get_args(s.PatchChange))
assert "fill" not in s.MemoryAssertStep.__annotations__
assert "output_probes" in s.ComparedCircuit.__annotations__
assert "address" in s.TestFailure.__annotations__
assert s.step.set_input(1,0)=={"set_input":{"target":1,"value":0}}
assert s.step.assert_memory("Data",[1])=={"assert_memory":{"target":"Data","words":[1]}}
assert s.step.memory_write("Data",fill=2,count=2)=={"memory_write":{"target":"Data","fill":2,"count":2}}

with s.managed() as ctx,ctx.client.create("edits.lrs") as project:
    catalog=ctx.client.plugin_catalog("input.wasm")
    tool=next(t for t in catalog["tools"] if t["id"]=="keyboard")
    props=s.tool_properties(tool,{"capacity":5,"trigger":"falling"})
    assert props=={"capacity":"5","trigger":"falling"}
    flag={"id":"f","properties":{"flag":{"type":"boolean"}},"property_schema":{"flag":{"enum":["false","true"]}}}
    assert s.tool_properties(flag,{"flag":False})=={"flag":"false"}
    for bad in ({"capacity":True},{"capacity":"5"},{"capacity":65},{"trigger":"absent"},{"absent":"x"}):
        try:
            s.tool_properties(tool,bad)
        except (TypeError,ValueError):
            pass
        else:
            raise AssertionError(bad)
    geom=ctx.client.component_geometry("Pin",facing="north")
    assert geom["facing"]=="north" and "facing_key" not in geom
    with project.edit(policy=s.RoutingPolicy(tunnel_policy="explicit")) as batch:
        sheet=batch.circuit(1)
        first=sheet.add("Pin",(0,0),label="A")
        sheet.move(first,(10,0))
        sheet.update(first,{"label":"Input","facing":"east"})
        out=sheet.add("Pin",(400,0),output=True,facing="west")
        sheet.connect(first["io"],out[0],style="tunnel",name="Bus")
        line=sheet.add_polyline([(0,400),(100,500),(200,500)],corner="hv")
        child=batch.add_circuit("Old")
        child.rename("New")
        child.set_main()
        sheet.set_main()
        child.reset_appearance()
        child.delete_definition()
        plugin=sheet.add_plugin({"plugin":catalog["id"],"version":catalog["version"],"path":"input.wasm"},
            "keyboard",(700,100),props=props,facing="west",font={"size":16},color=[1,2,3,255])
        sheet.update_plugin(plugin,props={"capacity":"7"},facing="south",font={"bold":True},color=[9,8,7,255])
    assert batch.change(first)["id"]==1
    assert [c["op"] for c in batch.changes_for(first)]==["add_component","move_component","update_component","connect_ports"]
    assert [c["op"] for c in batch.changes_for(line)]==["add_polyline"]
    assert batch.change(child)["name"]=="Old"
    assert batch.change(plugin)["facing"]=="west"
    snap=project.snapshot()["circuits"][0]
    keyboard=next(c for c in snap["components"] if c["id"]==batch.change(plugin)["id"])
    assert keyboard["facing"]=="south" and "facing_key" not in keyboard
    assert keyboard["font"]["bold"] and keyboard["color"]==[9,8,7,255]
    assert keyboard["plugin"]["properties"]["capacity"]=="7"
    endpoint=project.netlist()["circuits"][0]["nets"][0]["endpoints"][0]
    with project.edit() as edit:
        sheet=edit.circuit_by_agent_id(snap["agent_id"])
        assert sheet.endpoint(endpoint).port==endpoint["routing_port"]
        wire=sheet.wire(id=batch.changes_for(line)[0]["wire_ids"][0])
        sheet.remove_wire(wire)
        sheet.remove(sheet.by_agent_id(keyboard["agent_id"]))
    assert edit.changes_for(wire)[0]["op"]=="remove_wire"
    assert project.check(detail="ports")["ok"]
    try:
        with project.edit() as edit:
            sheet=edit.circuit(1)
            sheet.route_nets([[sheet.component(1)[0],sheet.component(2)["absent"]]])
    except s.CliError as error:
        assert error.route_details()["endpoint_index"]==1
        assert edit.operation_for(error)["op"]=="route_nets"
    else:
        raise AssertionError("expected invalid port")
    with project.edit(policy=s.RoutingPolicy(tunnel_policy="explicit")) as edit:
        sheet=edit.circuit(1)
        gate=sheet.add("NOT Gate",(400,500))
        child=sheet.extract("Gate",[gate],appearance={"kind":"default"})
        sheet.add_subcircuit(child,(900,500))
    assert edit.final(gate)["status"]=="moved" and edit.final(gate)["circuit"]==edit.change(child)["new_circuit_id"]
    assert edit.change(child)["new_circuit_id"]>1
    assert [c["op"] for c in edit.changes_for(child)]==["extract_subcircuit","add_component"]
    with project.edit(dry_run=True) as edit:
        sheet=edit.circuit(1)
        gate=sheet.add("NOT Gate",(1600,500))
        child=sheet.extract("Outer",[gate],appearance={"kind":"default"})
        grandchild=child.extract("Inner",[child.component(1)],appearance={"kind":"default"})
    assert edit.final(gate)["circuit"]==edit.change(grandchild)["new_circuit_id"]
    with project.edit(dry_run=True) as edit:
        sheet=edit.circuit(1)
        gate=sheet.add("NOT Gate",(1600,500))
        child=sheet.extract("Outer",[gate],appearance={"kind":"default"})
        child.remove(child.component(1))
    assert edit.final(gate)=={"status":"removed"}

with s.managed() as ctx,ctx.client.open("counter.lrs") as project:
    sim=project.simulation
    sim.open()
    target={"id":3,"port":"in"}
    run=sim.run(4,watch=[target],trace_window=2,capture={"watch":[target],"window":3})
    assert len(run["trace"])==2 and len(run["capture"]["boundaries"])==3
    deadline=s.step.run(2,until={"target":target,"op":"has_e"},require_match=True)
    test=sim.test([deadline],watch=[target],trace_window=1)
    assert not test["passed"] and len(test["failure"]["recent_trace"])==1
    result=sim.batch([{"steps":[s.step.assert_signal(target,"is_known")]},{"steps":[deadline]}],results="failures")
    assert [case["index"] for case in result["cases"]]==[1]
"#).unwrap();
    let reply = fixture.run(&["run", "policy.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn a6_cli_and_managed_sdk_project_the_same_edge_table() {
    let fixture = Fixture::new();
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/counter.lrs"),
        fixture.0.join("counter.lrs"),
    )
    .unwrap();
    let run = fixture.run(&[
        "sim",
        "run",
        "counter.lrs",
        "--ticks",
        "6",
        "--capture",
        r#"{"window":1,"watch":[3],"edge_summary":true,"max_edges":2,"include_table":true}"#,
    ]);
    let table = &run["data"]["capture"]["edge_summary"]["table"];
    assert_eq!(
        table,
        "@0 init Count=0x0\n@3 Count:0x1->0x2\n@5 Count:0x2->0x3\n# truncated: dropped 1 earlier edges"
    );
    fs::write(fixture.0.join("edges.py"),r#"
import slew as s
with s.managed() as ctx, ctx.client.open("counter.lrs") as project:
    sim = project.simulation
    config: s.CaptureConfig = {"window":1, "watch":[3], "edge_summary":True, "max_edges":2, "include_table":True}
    sim.open(capture=config)
    edges: s.EdgeSummary = sim.run(6)["capture"]["edge_summary"]
    assert sim.state()["capture"]["edge_summary"] == edges
    assert edges["signals"][0]["transitions"] == 3
    assert edges["events"][0]["changes"] == [{"signal":0,"before":"0001","after":"0010"}]
    assert sim.explain(3, history="recent")["history"]["target_transitions"][0]["tick"] == 3
    assert edges["signals"][0]["display_name"] == "Count"
    named = sim.run(1,capture={"watch":[{"id":3,"alias":"probe:q"}],"edge_summary":True})["capture"]
    assert named["edge_summary"]["signals"][0]["display_name"]=="probe:q"
    print(edges["table"])
"#).unwrap();
    let reply = fixture.run(&["run", "edges.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["data"]["stdout"].as_str().unwrap().trim(), table);
}

#[test]
fn guarded_sdk_preview_and_programming_use_final_geometry() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("review.py"),r#"
import slew as s

with s.managed() as ctx,ctx.client.create("review.lrs") as p:
    p.save()
    base=p.snapshot()
    def build(dry):
        with p.edit(dry_run=dry, guard={"revision":base["revision"],"source_sha256":base["source_sha256"]},
                    inspect=("diff","check","metrics","netlist")) as batch:
            top=batch.circuit(1)
            child=batch.add_circuit("Unit")
            child.add("Pin",(0,0),label="A")
            child.add("Pin",(0,0),output=True,label="Y")
            child.set_label("Unit",up="north",font={"italic":True},color=[4,5,6])
            child.set_label(font={"size":15})
            unit=top.add_subcircuit(child,(200,100),facing="south",label="U")
            gate=top.add("NOT Gate",s.place(x=s.align_port("in0",unit["Y"].x),
                y=s.align("bounds.top",unit.visual.bottom+41,snap="ceil")),facing="south")
            before=top.add("Pin",(0,500))
            after=top.add("Pin",s.place(x=before.x+200,y=before.y+60),output=True,facing="west")
            top.connect(before[0],after[0],waypoints=[s.via_x(before.visual.right+35,snap="ceil")])
            rom=top.add("ROM",(600,300),props={"bits":4,"address_bits":3})
            top.write_rom(rom,address=0,mode="replace",words=[2,2,2])
            top.write_rom(rom,address=1,mode="overlay",words=[5])
            pla=top.add("PLA ROM",(600,500))
            top.program_pla(pla,inputs=2,terms=1,outputs=1,input_plane=[["inverted","direct"]],output_plane=[[False]])
            top.edit_pla(pla,cells=[{"plane":"or","row":0,"column":0,"value":True}])
            trash=top.add("Pin",(700,700))
            top.remove(trash)
            clock=top.add("Clock",(600,700))
            top.move(clock,s.place(x=rom.x,y=rom.y+300))
        assert batch.final(trash)["status"]=="removed"
        assert batch.final(clock)["position"]==[600,600] and batch.change(clock)["position"]==[600,700]
        final=batch.final(gate)
        assert final["ports"][1]["position"][0]==batch.final(unit)["ports"][1]["position"][0]
        assert batch.change(gate)["alignment"][1]["rounding_delta"]>0
        return batch.result,final

    preview,gate=build(True)
    assert base==p.snapshot()
    commit,actual=build(False)
    assert preview["diff"]==commit["diff"] and gate==actual
    assert preview["netlist"]==p.netlist() and preview["metrics"]==p.metrics()
    assert preview["check"]==p.check()
    selected=p.snapshot(1,fields=["components"])
    assert len(selected["circuits"])==1 and "wires" not in selected["circuits"][0]
    component=next(c for c in selected["circuits"][0]["components"] if c["id"]==actual["id"])
    for key in ("bounds","ports","position","facing","visual_bounds"):
        assert actual[key]==component[key]
    try:
        build(False)
    except s.CliError as e:
        assert e.details["actual"]==commit["revision"]
    else:
        raise AssertionError("stale edit accepted")
    assert "cycles" in p.check(detail="all")
    assert "aliases" in p.netlist(1,include_bits=True,include_wires=True)["circuits"][0]
    assert "nets" in p.metrics(1,nets="all",labels="estimated",sort="wire_length")["circuits"][0]
    sim=p.simulation
    assert sim.truth_table("Unit",rows="abnormal")["rows"]==[]
    proof=sim.equivalence("Unit","Unit",match="explicit",pin_map={"A":"A","Y":"Y"},max_counterexamples=2)
    assert proof["equivalent"] and proof["match"]=="explicit"
    sim.open()
    obs={"issues":["x","e","width_mismatch"],"scope":"subtree","limit":4}
    assert "issues" in sim.state(observe=obs)
    assert sim.step(observe=obs,report=True)["report"]["batches"]==0
    assert sim.settle(observe=obs,report=True)["report"]["pending"] is False
    run=sim.run(1,path=["U"],observe=obs,state_scope="selected",include_state=True)
    assert run["state"]["circuit"]["name"]=="Unit"
    p.save()
    with ctx.client.open("review.lrs") as again:
        snapshot=again.snapshot()
        unit=next(d for d in snapshot["circuits"] if d["name"]=="Unit")
        assert unit["label"]["font"]["italic"] and unit["label"]["font"]["size"]==15
        parts={c["kind"]:c for d in snapshot["circuits"] for c in d["components"]}
        assert parts["PLA ROM"]["input_plane"]==[["inverted","direct"]]
        assert parts["PLA ROM"]["output_plane"]==[[True]]
        assert parts["ROM"]["contents"]==[[0,2],[1,5],[2,2],[3,0]]
"#).unwrap();
    let reply = fixture.run(&["run", "review.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn w10_managed_sdk_preflights_and_preserves_live_history() {
    let fixture = Fixture::new();
    fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/adder.lrs"),
        fixture.0.join("adder.lrs"),
    )
    .unwrap();
    fs::write(
        fixture.0.join("compare.py"),
        r#"
import slew as s
with s.managed() as ctx, ctx.client.open("adder.lrs") as p:
    sim=p.simulation
    sim.open(capture={"watch":["A","Sum"]})
    sim.set_input(7,label="A")
    before=sim.state(watch=["A","Sum"])
    history=sim.explain("Sum",history="recent")["history"]
    plan=sim.equivalence("Adder","Adder",max_evaluated=10,plan_only=True)
    assert plan["planned_total"]==256 and plan["evaluated_vectors"]==0
    assert plan["plan_only"] and not plan["within_budget"] and "equivalent" not in plan
    assert plan["match"]=="labels" and plan["circuit_b"]["output_probes"][0]["label"]=="Sum"
    table=sim.truth_table(fixed_inputs={"B":0},max_rows=1,plan_only=True)
    assert table["planned_total"]==16 and not table["within_budget"] and "rows" not in table
    test=[{"A":"XXXX","B":1},{"A":1,"B":"EEEE"}]
    result=sim.equivalence("Adder","Adder",strategy="vectors",vectors=test,max_evaluated=2)
    assert result["proof"]=="vectors" and result["vector_counts"]["explicit_vectors"]==2
    assert sim.truth_table(strategy="vectors",vectors=test,rows="abnormal",max_rows=1)["truncated"]
    assert sim.equivalence("Adder","Adder",strategy="sampled",samples=1,seed=17)["seed"]==17
    assert sim.state(watch=["A","Sum"])==before
    assert sim.explain("Sum",history="recent")["history"]==history
    with ctx.client.create("wide.lrs") as wide:
        with wide.edit() as batch:
            c=batch.circuit(1)
            c.add("Pin",(0,0),label="A",bits=32)
            c.add("Pin",(0,100),label="B",bits=32)
        assert wide.simulation.truth_table(plan_only=True)["planned_total"]==2**64
        try:
            wide.simulation.truth_table(four_state_corners=True)
        except s.CliError as exc:
            assert exc.code=="resource_limit" and exc.details["planned_vectors"]["binary"]==2**64
            assert exc.details["planned_total"]==2**64+6
        else:
            raise AssertionError("oversized table ran")
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "compare.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn w8_managed_sdk_checks_deadlines_and_cursor_scope() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("test.lrs"),
        super::memory_project::memory_project(),
    )
    .unwrap();
    fs::write(fixture.0.join("outcomes.py"),r#"
import slew as s
with s.managed() as ctx, ctx.client.open("test.lrs") as p:
    sim=p.simulation
    state=sim.open(report=True)
    assert state["fault"] is None and state["report"]["settled"]
    obs={"issues":["x","e"],"limit":1}
    page=sim.state(path=["Left"],observe=obs)
    assert page["observation"]["returned"]==1
    obs["cursor"]=page["observation"]["next_cursor"]
    assert sim.state(path=["Left"],observe=obs)["issues"]!=page["issues"]
    assert sim.tick(report=True)["report"]["settled"]
    try:
        sim.state(path=["Left"],observe=obs)
    except s.CliError as e:
        assert e.code=="invalid_arguments"
    else:
        raise AssertionError("stale cursor accepted")
    assert sim.run(1,path=["Left"],include_state=True)["state"]["circuit"]["name"]=="Bank"
    assert sim.run(1,path=["Left"],include_state=True,state_scope="root")["state"]["path"]==[]
    stop={"target":"Left/Clk","op":"has_e"}
    for invalid in (lambda: sim.run(until=stop),lambda: sim.run(1,state_scope="root"),
                    lambda: sim.run(1,require_match=False),lambda: s.step.run(1,require_match=False)):
        try:
            invalid()
        except ValueError:
            continue
        raise AssertionError("invalid arguments accepted")
    try:
        sim.run(0,until=stop)
    except s.CliError as e:
        assert e.code=="deadline_expired" and e.details["deadline"]["require_match"]
        assert e.details["fault"] is None and e.details["report"]["settled"]
    else:
        raise AssertionError("missed deadline accepted")
    assert "matched_condition" not in sim.run(0,until=stop,require_match=False)
    step=s.step.run(0,until=stop)
    assert "require_match" not in step["run"]
    test=sim.test([step],report=True)
    assert test["failure"]["deadline"]["expired"] and test["fault"] is None
    assert sim.batch([{"steps":[s.step.run(0,until=stop,require_match=False)]}],report=True)["passed"]
    saved=sim.checkpoint(report=True)
    assert sim.memory_write([1],label="Data",path=["Left"],report=True)["report"]["settled"]
    assert sim.restore(saved["checkpoint_id"],report=True)["report"]==saved["report"]
"#).unwrap();
    let reply = fixture.run(&["run", "outcomes.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
    let predicate = r#"{"target":"Left/Clk","op":"has_e"}"#;
    let run = fixture.run(&[
        "sim", "run", "test.lrs", "--until", predicate, "--ticks", "0",
    ]);
    assert_eq!(run["error"]["code"], "deadline_expired");
    let optional = fixture.run(&[
        "sim",
        "run",
        "test.lrs",
        "--until",
        predicate,
        "--ticks",
        "0",
        "--require-match",
        "false",
    ]);
    assert_eq!(
        optional["data"]["deadline"]["require_match"], false,
        "{optional}"
    );
}

#[test]
fn w7_managed_sdk_measures_geometry_and_continues_rankings() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("label_metrics.py"),r#"
import slew as s
with s.managed() as ctx, ctx.client.create("labels.lrs",id_seed="labels") as p:
    props={"text":"WWWWWW\n引脚","valign":"center"}
    geom=ctx.client.geometry("Text",properties=props,labels="measured")
    assert geom==p.component_geometry("Text",properties=props,labels="measured")
    assert geom["label_source"]=="renderer_measured"
    assert p.geometry("Text",properties=props)["label_source"]=="core_estimate"
    prefix=s.PatchBuilder()
    sheet=s.CircuitBuilder(prefix,1)
    sheet.add("Text",(0,0),props=props)
    sheet.add("Pin",(100,200),label="A")
    sheet.add("Pin",(400,200),label="B")
    prefix.reset_appearance(1)
    op=prefix.pop_plan()
    options:s.MetricsOptions={"quality":True,"text_scope":"static","labels":"measured","sort":"bends","circuit":1}
    detailed=p.plan(op,after=prefix,inspect=["metrics"],metrics_options=options)["metrics"]
    dry=p.patch(prefix.ops+(op,),dry_run=True,inspect=["metrics"],metrics_options=options)
    assert detailed==dry["metrics"]
    with p.edit(dry_run=True,inspect=["metrics"],metrics_options=options) as batch:
        batch.patch.reset_appearance(1)
    assert batch.result["metrics"]["totals"]["bends"]==0
    candidate=p.plan(op,after=prefix,inspect=["metrics"])["metrics"]
    assert p.metrics()["totals"]["components"]==0
    result=p.patch(prefix.ops+(op,),inspect=["metrics"])
    assert candidate==result["metrics"]==p.metrics()
    assert detailed==p.metrics(**options)
    assert detailed["totals"]["label_overlaps"]==0
    assert candidate["query"]=={"nets":"all","sort":"wire_length"}
    first=p.metrics(1,net_limit=1,labels="measured",nets="top10",sort="span")["circuits"][0]
    assert first["layout"]["labels"]["items"][0]["bounds"]==geom["label_bounds"]
    second=p.metrics(1,net_cursor=first["next_cursor"],labels="measured",nets="top10",sort="span")["circuits"][0]
    assert "next_cursor" not in second and first["nets_total"]==2
    assert first["nets"]+second["nets"]==p.metrics(1,sort="span")["circuits"][0]["nets"]
    nets = {s.net_id(n): n for n in p.netlist(1,include_wires=True)["circuits"][0]["nets"]}
    for metric in first["nets"]+second["nets"]:
        assert s.net_id(metric) == metric["id"] == nets[metric["id"]]["net_id"]
"#).unwrap();
    let reply = fixture.run(&["run", "label_metrics.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn authoring_proposals() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("authoring_proposals.py"),
        r#"
import slew as s
with s.managed() as ctx,ctx.client.create("plans.lrs",id_seed="review") as p:
    p.save()
    before=p.snapshot()
    sim=p.simulation
    sim.open()
    cp=sim.checkpoint()
    state=sim.state()
    prefix=s.PatchBuilder()
    sheet=s.CircuitBuilder(prefix,1)
    a=sheet.add("Pin",(0,100),label="A")
    gate=sheet.add("NOT Gate",(200,100))
    y=sheet.add("Pin",(400,100),label="Y",output=True,facing="west")
    sheet.layout(columns=[[gate],[y]],pinned=[a],keep_facing=[gate])
    op=prefix.pop_plan()
    layout=p.plan(op,after=prefix)
    assert layout==p.plan(op,after=prefix)
    checked=p.plan(op,after=prefix,inspect=["check"])
    assert checked["check"]["scope"]=="definition" and "check" not in layout
    preview=p.patch(prefix.ops+(op,),dry_run=True,inspect=["check"])
    assert checked["check"]==preview["check"] and checked["check"]!=p.check()
    assert p.snapshot()==before and sim.state()==state
    for bad in [None,["bad"]]:
        try:p.call("project_plan",op=op,prefix_ops=prefix.ops,inspect=bad)
        except s.CliError as e: assert e.code=="invalid_arguments"
        else:assert False
    assert layout["proposal"]["ordered_columns"]==[[2],[3]]
    assert layout["proposal"]["placements"][0]["pinned"]
    moves=layout["proposal"]["placements"]
    assert moves[1]["column"]==0 and moves[1]["row"]==0 and not moves[1]["rotated"]
    assert moves[1]["facing"]==moves[1]["previous_facing"] and moves[1]["keep_facing"]
    selective=s.PatchBuilder()
    selected=s.CircuitBuilder(selective,1)
    selected.move(selected.component(moves[1]["id"]),moves[1]["position"])
    partial=p.patch(prefix.ops+selective.ops,dry_run=True,guard={"revision":layout["base_revision"]})
    assert partial["changes"][-1]["id"]==moves[1]["id"]
    sheet.route_nets([[a[0],gate["in0"]],[gate["out"],y[0]]],order="request",explain=True)
    guide={"waypoints":[{"x":150}]}
    sheet.extract("Cell",[gate],position=(140,80),appearance={"width":100,"height":60,"title":"U"},
        boundaries=[s.Boundary(a[0],"D",(100,100),(0,20),guide,{"waypoints":[{"x":60}]}),
                    s.Boundary(y[0],"Q",symbol_at=(100,20))])
    cut=prefix.pop_plan()
    plan=p.plan(cut,after=prefix)
    assert plan==p.plan(cut,after=prefix)
    checked_cut=p.plan(cut,after=prefix,inspect=["check"])
    assert checked_cut["resolved_op"]==plan["resolved_op"]
    assert checked_cut["check"]["scope"]=="definition"
    assert any(d["code"]=="floating_input" for d in checked_cut["check"]["diagnostics"])
    data=plan["proposal"]
    assert data["candidate_ids"]==[2] and data["position"]==[140,80]
    assert data["boundaries"][0]["drivers"][0]["id"]==1
    assert data["boundaries"][1]["output"] and data["budget"]["generated_pins"]==2
    for bad in [dict(cut,boundaries=[cut["boundaries"][0]]*2),
                dict(cut,boundaries=[dict(cut["boundaries"][0],bits=2)])]:
        try:p.patch(prefix.ops+(bad,))
        except s.CliError as e:assert "boundaries" in e.details["field_path"]
        else:assert False
    reset=p.patch(prefix.ops+(cut,{"op":"reset_appearance","circuit":2}),dry_run=True)
    assert reset["changes"][-1]["symbol"]["kind"]=="default"
    assert p.snapshot()==before and sim.state()==state
    sim.restore(cp["checkpoint_id"])
    prefix.append(plan['resolved_op'])
    dry=p.patch(prefix,dry_run=True,guard={"revision":plan["base_revision"]})
    actual=p.patch(prefix,guard={"revision":plan["base_revision"]})
    assert dry["changes"]==actual["changes"]
    assert actual["changes"][-1]["slots"]==data["slots"]
    assert all(n["explanation"]["measured"] is None for n in actual["changes"][-2]["nets"])
    snapshot=p.snapshot()
    child=snapshot["circuits"][1]
    assert data["recipe"]["title"]=="U" and data["recipe"]==actual["changes"][-1]["recipe"]
    assert child["appearance"]["kind"]=="custom"
    assert "title" not in child["appearance"]
    assert p.check()["ok"]
    p.save()
    with ctx.client.open("plans.lrs") as reopened:
        durable=reopened.snapshot()["circuits"]
        assert durable[1]==child
        for key in ("components","wires"):
            assert [(v["agent_id"],v.get("position"),v.get("from"),v.get("to")) for v in durable[0][key]]==[(v["agent_id"],v.get("position"),v.get("from"),v.get("to")) for v in snapshot["circuits"][0][key]]
        assert reopened.check()["ok"]
    update=s.PatchBuilder()
    cell=s.CircuitBuilder(update,2)
    cell.update_appearance(bindings=[s.AppearancePort(cell.component(2),position=(0,40))])
    assert p.plan(update.ops[0])["proposal"]["parent_contacts"]
    p.patch(update)
    now=p.snapshot()
    assert now["circuits"][0]["wires"]==snapshot["circuits"][0]["wires"]
    art=now["circuits"][1]["appearance"]
    assert art["shape_count"]==child["appearance"]["shape_count"]
    assert art["ports"][1]==child["appearance"]["ports"][1]
    try:p.patch([{"op":"set_appearance","circuit":2,"require_all_pins":True,"replace_artwork":True}])
    except s.CliError as e:assert len(e.details["missing_pins"])==2
    else:assert False
    assert p.snapshot()==now
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "authoring_proposals.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn exact_routing() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("exact_routing.py"),
        r#"
import slew as s
with s.managed() as ctx,ctx.client.create("routes.lrs") as p:
    with p.edit() as batch:
        sheet=batch.circuit(1)
        src=sheet.add("Pin",(0,40))
        a=sheet.add("Pin",(200,40),facing="west",output=True)
        b=sheet.add("Pin",(100,160),facing="north",output=True)
        c=sheet.add("Pin",(300,40))
        d=sheet.add("Pin",(500,40),facing="west",output=True)
        sheet.route_nets([s.NetSpec([a[0],b[0],src[0]],root=src[0],
            taps=[s.Tap(b[0],s.place(x=b.x,y=src.y))],allow_reverse=False,
            tap_search="reject",hard_limits={"max_crossings":0}),
            s.NetSpec([c[0],d[0]],waypoints=[(400,40)])],order="request",explain=True)
    result=batch.result["changes"][-1]
    assert result["routing_order"]==[0,1]
    first,second=[n["explanation"] for n in result["nets"]]
    assert first["root"]=={"id":1,"port":0} and first["reversed"] is False
    assert first["measured"]["crossings"]==0 and second["trial_index"]==1
    assert second["guide"]["waypoints"]==[[400,40]]
    nets=p.netlist(1,include_wires=True)["circuits"][0]["nets"]
    wires=next(n["wires"] for n in nets if n["net_id"]==first["measured"]["id"])
    assert set(first["wire_ids"])=={w["id"] for w in wires}
    assert sum([100,40] in (w["from"],w["to"]) for w in wires)==3
    with p.edit() as batch:
        sheet=batch.circuit(1)
        a=sheet.add("Pin",(0,300))
        b=sheet.add("Pin",(200,300),facing="west",output=True)
        sheet.connect_net([b[0],a[0]],root=a[0],taps=[s.Tap(b[0],(100,300))],explain=True)
    assert len(batch.result["changes"][-1]["wire_ids"])==2
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "exact_routing.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn committed_bit_graphs() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("committed_bit_graphs.py"),r#"
import slew as s
with s.managed() as ctx,ctx.client.create("trace.lrs") as p:
    with p.edit() as batch:
        main=batch.circuit(1)
        child=batch.add_circuit("Split")
        bus=child.add("Pin",(0,0),bits=4,label="Bus")
        split=child.add("Splitter",(150,0),props={"input_bits":4,"fanout":2,"mapping":[0,0,0,1]})
        hi=child.add("Pin",(320,0),label="Hi",facing="west",output=True)
        child.connect(bus[0],split[0])
        child.connect(split[2],hi[0])
        for row in [1,2]:
            a=main.add("Pin",(0,row*200),bits=4,label=f"A{row}")
            inst=main.add_subcircuit(child,(240,row*200),label=f"U{row}")
            main.connect(a[0],inst["Bus"])
    sim=p.simulation
    capture={"window":4,"watch":["A2","U2/Hi"],"abnormal_changes":True,"scope":"subtree"}
    sim.open(capture=capture)
    sim.set_input(8,label="A2")
    history=sim.explain("U2/Hi",history="recent")["history"]
    assert history["target_transitions"][0]["after"]=="1"
    assert history["related_transitions"][0]["after"]=="1000"
    assert history["related_transitions"][0]["path"]==[]
    before=sim.state()
    graph=sim.explain("Hi",path=["U2"],bits=[0])
    assert graph==sim.explain("U2/Hi",bits=[0])
    assert graph["nodes"][0]["resolved"]=="1"
    assert any(n["bit"]==3 and n["drive"]=="1" and n["path"]==[] for n in graph["nodes"])
    assert sim.explain("U1/Hi")["nodes"][0]["resolved"]=="0"
    for args in ({"bits":[]},{"bits":[1]},{"bits":[0,0]},{"max_depth":33},{"max_nodes":0}):
        try:sim.explain("U2/Hi",**args)
        except s.CliError:pass
        else:assert False
    assert sim.state()==before
    steps=[s.step.assert_signal("U2/Hi","eq",1)]
    result=sim.test(steps,explain_on_failure=True,watch=["U2/Hi"])
    failure=result["failure"]
    assert failure["recent_trace"] and failure["explanation"]["nodes"][0]["resolved"]=="0"
    batch=sim.batch([{"steps":steps}],explain_on_failure={"target":"U2/Hi","bits":[0],"max_nodes":1})
    assert batch["cases"][0]["failure"]["explanation"]["truncated"]
    isolated=[s.step.set_input("A2",8),s.step.assert_signal("U2/Hi","eq",0)]
    options={"selection":"strict","history":"recent"}
    single=sim.test(isolated,capture=capture,explain_on_failure=options)
    batch=sim.batch([{"steps":isolated}],capture=capture,explain_on_failure=options)
    for case in [single,batch["cases"][0]]:
        assert case["capture"]["retained_boundaries"]==2
        assert case["failure"]["explanation"]["history"]["target_transitions"][0]["after"]=="1"
    assert sim.state()==before
    sim.set_enabled(False)
    sim.set_input(0,label="A2")
    before=sim.state()
    pending=sim.explain("U2/Hi",max_depth=0)
    assert pending["pending"] and pending["truncation"]==["max_depth"]
    assert pending["pending_count"]==before["pending_count"] and sim.state()==before
"#).unwrap();
    let reply = fixture.run(&["run", "committed_bit_graphs.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn pinned_branch_contacts() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("pinned_branch_contacts.py"),
        r#"
import slew as s
from collections import defaultdict

def first_contacts(wires, terminal):
    # Traverse normalized endpoints only. Interior crossings stay insulated.
    neighbors = defaultdict(set)
    for wire in wires:
        a, b = tuple(wire["from"]), tuple(wire["to"])
        neighbors[a].add(b)
        neighbors[b].add(a)
    visited, contacts, stack = set(), set(), [terminal]
    while stack:
        v = stack.pop()
        if v in visited:
            continue
        visited.add(v)
        if v[0] == 100:
            contacts.add(v)
        else:
            stack.extend(neighbors[v])
    return contacts

with s.managed() as ctx, ctx.client.create("pinned.lrs") as p:
    before = p.snapshot()
    for batch in (False, True):
        for a,b,mode,valid,search in [(60,180,"direct",True,"reject"),(110,120,"guided",True,"reject"),
                               (140,100,"guided",False,"reject"),(160,80,"direct",False,"reject"),(140,100,"guided",True,"bounded")]:
            try:
                with p.edit(dry_run=valid) as edit:
                    sh = edit.circuit(1)
                    src = sh.add("Pin",(0,0))
                    x = sh.add("Pin",(240,80),output=True,facing="west")
                    y = sh.add("Pin",(240,160),output=True,facing="west")
                    ports = [x[0],y[0],src[0]]
                    choices = dict(root=src[0],tap_search=search,trunk=[(100,0),(100,200)],route_mode=mode,
                                   taps=[s.Tap(x[0],(100,a)),s.Tap(y[0],(100,b))])
                    if batch:
                        sh.route_nets([s.NetSpec(ports,**choices)],order="request",explain=True)
                    else:
                        sh.connect_net(ports,**choices,explain=True)
                assert valid, edit.result
                wires = edit.result["changes"][-1]["wires"]
                assert first_contacts(wires,(240,80)) == {(100,a)}
                assert first_contacts(wires,(240,160)) == {(100,b)}
            except s.CliError as err:
                assert not valid, err
                d = err.route_details()
                assert d["op_index"] == 3 and d["attribution"] == "exact"
                assert d["tap_index"] == d["endpoint_index"] == 0 and d["endpoint"]["id"] == 2
                assert d["tap_at"] == [100,a] and d["conflict_point"] == [100,b]
                assert d["field_path"] == ("nets[0]." if batch else "") + "taps[0].at"
                if batch:
                    assert d["net_index"] == 0
            assert p.snapshot() == before
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "pinned_branch_contacts.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn index_layout_and_cut_selectors() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("index_layout_and_cut_selectors.py"),r#"
import slew as s
def verify(change: s.PatchChange) -> None:
    if change["op"] == "layout_circuit":
        columns: list[list[int]] = change["ordered_columns"]
        placements: list[s.PlannedPlacement] = change["placements"]
        assert len(placements) == 3
        if "columns" in change:
            assert columns == [[1,3],[2]] and len(change["columns"]) == 2
    elif change["op"] == "extract_subcircuit":
        slots: list[s.AppearancePortSnapshot] = change["slots"]
        assert len(slots) == len(change["boundary_pins"]) == 2
        assert "boundaries" in change and len(change["boundaries"]) == 2
    elif change["op"] == "auto_partition":
        group = change["extracted"][0]
        generated: int = group["generated_components"]
        pins: list[s.BoundaryPin] = group["boundary_pins"]
        assert generated == len(pins) == len(group["slots"]) == 2
        assert "groups" in change and "boundaries" in change["groups"][0]

assert {"ordered_columns","placements"} <= s.LayoutChange.__required_keys__
assert {"columns","partial_columns","nets"} <= s.LayoutChange.__optional_keys__
assert {"keep_facing","lock_x","lock_y","connectivity","single_fanout"} <= s.LayoutChange.__required_keys__
assert "slots" in s.ExtractChange.__required_keys__
assert {"generated_components","boundary_pins","slots"} <= s.ExtractedGroup.__required_keys__
with s.managed() as ctx, ctx.client.create("selectors.lrs") as p:
    with p.edit() as first:
        main=first.circuit(1)
        a=main.add("Pin",(0,0),label="A")
        y=main.add("Pin",(320,0),output=True,facing="west",label="Y")
        clock=main.add("Clock",(0,250))
        main.layout(columns=[[a,clock],[y]], keep_facing=[a])
        main.layout(keep_facing=[a])
        source=first.add_circuit("Source")
        src=source.add("Pin",(0,100))
        gate=source.add("NOT Gate",(200,100))
        dst=source.add("Pin",(400,100),output=True,facing="west")
        source.connect(src[0],gate["in0"])
        source.connect(gate["out"],dst[0])
    assert [c["op"] for c in first.changes_for(a)] == ["add_component","layout_circuit","layout_circuit"]
    for ref in (clock,y):
        assert [c["op"] for c in first.changes_for(ref)] == ["add_component","layout_circuit","layout_circuit"]
    for c in first.changes_for(a)[1:]:
        verify(c)
    for partition in (False, True):
        with p.edit(dry_run=not partition) as edit:
            work=edit.circuit_by_agent_id(first.change(source)["agent_id"])
            outside=work.by_agent_id(first.final(src)["agent_id"])
            inside=work.component(2)
            other=edit.circuit(1).component(2)
            boundaries=[s.Boundary(outside[0],"D",symbol_at=(0,20)),
                        s.Boundary(inside["out"],"Q",symbol_at=(100,20))]
            options=dict(position=(140,80),boundaries=boundaries,appearance={"width":100,"height":60})
            if partition:
                work.partition([s.PartitionGroup("Cell",[inside],**options)])
            else:
                work.extract("Cell",[inside],**options)
        op = "auto_partition" if partition else "extract_subcircuit"
        assert [c["op"] for c in edit.changes_for(outside)] == [op]
        assert edit.changes_for(outside) == edit.changes_for(inside)
        assert edit.changes_for(other) == []
        change=edit.changes_for(outside)[0]
        verify(change)
        group=change["extracted"][0] if partition else change
        child=edit.circuit(group["circuit_id"] if partition else group["new_circuit_id"])
        assert edit.change(child)==edit.change(work.component(group["instance_id"]))==change
        assert len(group["boundary_pins"])==2
        assert all(edit.change(child.component(pin["id"]))==change for pin in group["boundary_pins"])
"#).unwrap();
    let reply = fixture.run(&["run", "index_layout_and_cut_selectors.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn protocol2_bridge_authenticates_first_and_sdk_rejects_invalid_replies_once() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("protocol.py"),r#"
import io, json, os, socket
from unittest.mock import patch
from pathlib import Path
import slew as sdk

host, port = os.environ["SLEW_CLI_ADDR"].split(":")
token = os.environ["SLEW_CLI_TOKEN"]
def connect():
    return socket.create_connection((host,int(port)),timeout=3)

for message in [
    {"auth":token, "protocol":2},
    {"protocol":2,"tool":"project_create","arguments":{"path":"early.lrs"}},
]:
    with connect() as peer:
        peer.sendall(json.dumps(message).encode()+b"\n")
        assert peer.recv(1)==b""

with connect() as peer, peer.makefile("rwb") as stream:
    def send(obj):
        stream.write(json.dumps(obj).encode()+b"\n")
        stream.flush()
    def read():
        response=json.loads(stream.readline())
        assert type(response["protocol"]) is int and response["protocol"]==2
        return response
    send({"auth":token})
    assert read()=={"protocol":2,"ok":True,"data":{}}
    send({"protocol":2,"tool":"project_create","arguments":{"path":"early.lrs"}})
    session = read()["data"]["session_id"]
    for header in [{},{"protocol":1},{"protocol":3},{"protocol":"2"},{"protocol":None}]:
        send({**header,"tool":"project_save","arguments":{"session":session}})
        error = read()["error"]
        assert error["code"]=="unsupported_protocol"
        assert error["details"]=={"expected":2,"received":header.get("protocol")}
    send({"protocol":2,"tool":"project_patch","arguments":{"session":session,"ops":[],"guard":None}})
    assert read()["error"]["code"]=="invalid_arguments"
    send({"protocol":2,"tool":"project_snapshot","arguments":{"session":session}})
    snapshot=read()["data"]
    assert snapshot["revision"]==0 and not snapshot["has_baseline"]
    assert "source_sha256" not in snapshot
    assert not Path(__file__).with_name("early.lrs").exists()

for bad in [
    b'{"ok":true,"data":{}}', b'{"protocol":1,"ok":true,"data":{}}',
    b'{"protocol":"2","ok":true,"data":{}}', b'{"protocol":2.0,"ok":true,"data":{}}',
    b'{"protocol":2,"ok":1,"data":{}}', b'{"protocol":2,"ok":true,"data":[]}',
    b'{"protocol":2,"ok":false,"error":{}}', b'{"protocol":2,"ok":true,"error":{},"data":{}}',
    b'{"protocol":1,"protocol":2,"ok":true,"data":{}}', b'[]', b'invalid',
]:
    client=sdk.Client.__new__(sdk.Client)
    client._reader=io.BytesIO(bad+b"\n")
    client._writer=io.BytesIO()
    try:
        client.call("project_save",session="one")
    except sdk.CliError as exc:
        assert exc.code in {"invalid_json","unsupported_protocol"}
    else:
        raise AssertionError(bad)
    assert json.loads(client._writer.getvalue())=={"protocol":2,"tool":"project_save","arguments":{"session":"one"}}

class Peer(io.BytesIO):
    def __init__(self):
        self.sent=[]
    def write(self, frame):
        self.sent.append(json.loads(frame))
        return len(frame)
    def readline(self):
        return b'{"protocol":1,"ok":true,"data":{}}\n'
    def makefile(self, mode):
        stream=Peer()
        stream.sent=self.sent
        return stream

peer=Peer()
with patch.object(socket,"create_connection",return_value=peer):
    try:
        sdk.Client._connect("127.0.0.1:9000","test")
    except sdk.CliError as exc:
        assert exc.code=="unsupported_protocol"
    else:
        raise AssertionError("mismatched auth reply")
assert peer.sent==[{"auth":"test"}]
"#).unwrap();
    let result = fixture.run(&["run", "protocol.py"]);
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["data"]["requests_served"], 2);
}

#[test]
fn w1_identity_index_and_scoped_replay() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("journal.py"),r#"
import slew as s
from typing import get_args, get_type_hints

def invalid(fn):
    try: fn()
    except (ValueError,TypeError): return
    raise AssertionError(fn)

# The builder owns a deeply frozen value. Even tuple-contained axes are scoped.
src=s.PatchBuilder()
sheet=s.CircuitBuilder(src,1)
a=sheet.add("Pin",(0,0))
props={"font":{"size":14}}
b=sheet.add("Pin",(300,0),props=props)
props["font"]["size"]=18
sheet.route_nets((s.NetSpec((a[0],b[0]),waypoints=(s.via_x(a.x+100),)),))
snap=src.ops
assert snap[1]["properties"]["font"]["size"]==14
assert snap[2]["nets"][0]["waypoints"][0]["x"]["of"]=={"alias":a.selector}
try: snap[1]["properties"]["font"]["size"]=20
except TypeError: pass
else: raise AssertionError("mutable snapshot")
foreign=s.CircuitBuilder(s.PatchBuilder(),1)
for action in (lambda: foreign.add("Pin",s.place(x=a.x,y=0)),
               lambda: sheet.add("Pin",(True,0)),lambda: sheet.add("Pin",(0,0),bits=True),
               lambda: src.move_component((0,0),target={"alias":"x","id":1}),
               lambda: src.remove_component(target=True),
               lambda: src.remove_component(target={"id":"bad"}),
               lambda: sheet.add("Constant",(0,0),props={"value":True}),
               lambda: a.x+True,
               lambda: a.y-False,
               lambda: src.write_rom(1,address=0,mode="overlay"),
               lambda: src.write_rom(1,address=0,mode="overlay",words=[1],hex_path="missing"),
               lambda: src.write_rom(1,address=0,mode="overlay",words=(True,)),
               lambda: sheet.edit_pla(a,cells=({"row":0,"column":0,"plane":"or","value":1},)),
               lambda: sheet.edit_pla(a,cells=({"row":0,"column":0,"plane":"and","value":False},)),
               lambda: sheet.add_plugin("plugin","tool",(0,0),version="1",props={"x":3})):
    invalid(action)
assert src.ops==snap
with s.managed() as ctx, ctx.client.create("journal.lrs",id_seed="w1") as p:
    with p.edit() as edit:
        main=edit.circuit(1)
        child=edit.add_circuit("Child",alias="child")
        c=child.add("Pin",(0,0),label="before",alias="item")
        main.add("Pin",(0,0),alias="same")
        child.add("Pin",s.place(x=c.x+200,y=c.y),output=True)
        edit.patch.connect_ports({"label":"before","port":0},{"id":2,"port":0},owner=2)
        child.update(child.component(1),{"label":"after"})
        edit.patch.connect_ports({"label":"after","port":0},{"id":2,"port":0},owner="child")
        gone=edit.add_circuit("Gone")
        part=gone.add("Clock",(0,0))
        gone.delete_definition()
    wires=edit.result["changes"][4]["wires"]
    assert wires
    for segment in wires:
        ref=child.wire(id=segment["id"])
        assert edit.change(ref)["op"]=="connect_ports"
        assert edit.final(ref)["status"]=="present"
    tag=edit.change(c)["agent_id"]
    k=edit.change(child)["agent_id"]
    expected=["add_component","add_component","connect_ports","update_component","connect_ports"]
    for owner in [child,edit.circuit(2),edit.circuit_by_agent_id(k)]:
        for ref in [owner.component("item"),owner.component(1),owner.by_agent_id(tag)]:
            assert edit.change(ref)==edit.change(c)
            assert [v["op"] for v in edit.changes_for(ref)]==expected
            assert [v["op"] for v in edit.changes_for(ref,roles=("write",))]==["update_component"]
            assert edit.final(ref)["status"]=="present"
    assert edit.final(main.component(1))["agent_id"]!=tag
    assert edit.final(edit.circuit_by_agent_id(k).component("same"))["status"]=="wrong_scope"
    assert edit.final(child.component(999))["status"]=="unknown"
    assert edit.final(gone)["status"]==edit.final(part)["status"]=="removed"
    paths={u["field_path"] for u in edit.result["identity"]["operations"]}
    assert {"from","to","position.x.of","position.y.of"}<=paths
    invalid(lambda:edit.final(a))
    with p.edit(dry_run=True) as chain:
        sheet=chain.circuit(1)
        g=sheet.add("NOT Gate",(300,500))
        first=sheet.extract("One",[g],appearance={"kind":"default"},instance_alias="one")
        second=first.extract("Two",[first.component(1)],appearance={"kind":"default"})
        second.remove(second.component(1))
    assert chain.final(g)["status"]=="removed"
    assert chain.change(sheet.component("one"))==chain.change(first)
    assert [u["op"] for u in chain.changes_for(g,follow=True)]==["add_component","extract_subcircuit","extract_subcircuit","remove_component"]
    assert len(chain.changes_for(g))==2
    assert [e["kind"] for e in chain.result["identity"]["lineage"]]==["move","move","remove"]
    with p.edit(dry_run=True) as preview:
        sheet=preview.circuit(1)
        g=sheet.add("NOT Gate",(300,500))
        child=sheet.extract("Nested",[g],appearance={"kind":"default"})
    assert preview.result["moved"][0]["agent_id"]==preview.change(g)["agent_id"]
    assert preview.final(g)["agent_id"]==preview.final(child.component(1))["agent_id"]
    assert preview.final(sheet.component(1))["status"]=="present"
    with p.edit(dry_run=True) as split:
        sheet=split.circuit(1)
        line=sheet.add_polyline([(0,200),(400,200)])
        cut=sheet.add("Pin",(200,200))
    wire=sheet.wire(id=split.changes_for(line)[0]["segments"][0]["id"])
    assert split.final(wire)["status"]=="split" and len(split.final(wire)["survivors"])==2
    assert split.result["identity"]["cuts"][0]["reason"]=="terminal"
    with p.edit(dry_run=True) as merged:
        sheet=merged.circuit(1)
        line=sheet.add_polyline([(0,200),(400,200)])
        cut=sheet.add("Pin",(200,200))
        g=sheet.add("NOT Gate",(600,500))
        sheet.extract("Unrelated",[g],appearance={"kind":"default"})
        sheet.remove(cut)
    inserted=merged.changes_for(line)[0]["segments"][0]
    wire=sheet.wire(agent_id=inserted["agent_id"])
    assert merged.final(wire)["status"]=="merged", merged.result["identity"]
    assert len(merged.final(wire)["survivors"])==1
    assert {"merge","split"}<={e["kind"] for e in merged.result["identity"]["lineage"]}
    # Supply a successful reply without a geometry projection.
    bare=p.edit()
    bare.result=p.patch([])
    assert bare.final(bare.circuit(1).component(1))["status"]=="not_projected"
    with p.edit() as base:
        sheet=base.circuit(1)
        sheet.add_wire((200,400),(400,400))
    with p.edit(dry_run=True) as extension:
        sheet=extension.circuit(1)
        sheet.add_raw_wire((0,400),(200,400))
    inserted=extension.result["changes"][0]
    assert inserted["agent_id"]!=inserted["wire_agent_ids"][0]
    assert extension.final(sheet.wire(id=inserted["id"]))["status"]=="ambiguous"
    assert extension.final(sheet.wire(agent_id=inserted["agent_id"]))["status"]=="merged"
    assert extension.change(sheet.wire(agent_id=inserted["agent_id"]))==inserted
    try:
        with p.edit() as failed:
            child=failed.add_circuit("Crossing")
            a=child.add("Pin",(0,100))
            b=child.add("Pin",(200,100),output=True,facing="west")
            child.connect_net([a[0],b[0]],hard_limits={"max_crossings":0})
            child.add_wire((100,0),(100,200))
    except s.CliError as e:
        assert e.details["attribution"]=="joint" and e.details["constraint_op_index"]==3
        assert failed.operation_for(e) is None
        assert [op["op"] for op in failed.operations_for(e)]==["connect_net","add_wire"]
        assert failed.operation_for(s.CliError("invalid_edit","",{"op_index":1})) is None
    else: raise AssertionError("crossing accepted")
"#).unwrap();
    let reply = fixture.run(&["run", "journal.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn w1_patch_and_plan_types_cover_rust_and_reject_invalid_usage() {
    let fixture = Fixture::new();
    for (command, path) in [("sdk", "slew.py"), ("stubs", "slew.pyi")] {
        let result = fixture.run(&["python", command, "--output", path]);
        assert_eq!(result["ok"], true, "{result}");
    }
    let check = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .current_dir(&fixture.0)
        .args(["-c", r#"
import sys, typing
import slew as s

def tags(union):
    return {tag for op in typing.get_args(union) for tag in typing.get_args(typing.get_type_hints(op)["op"])}

rust = set(sys.argv[2:])
assert tags(s.PatchOp) == rust, tags(s.PatchOp) ^ rust
assert tags(s.PatchChange) == rust, tags(s.PatchChange) ^ rust

# Submit one builder-produced example of every variant to the real plan gate.
# Each is an independent request against the same unchanged inverter.
ports = [{"id":1, "port":0}, {"id":2, "port":1}]
points = [(0, 300), (100, 300)]
ops = (s.PatchBuilder().add_circuit("Child").rename_circuit("Other").remove_circuit()
       .set_label("Board").set_circuit_visibility("private").set_main_circuit().add_component("Pin", (0, 300))
       .move_component((0, 300), target=1).update_component({"label":"IN"}, target=1)
       .remove_component(target=1).add_plugin("keys", (0, 0), plugin="input", version="1")
       .update_plugin({"capacity":"8"}, target=1).write_rom(1, address=0, mode="overlay", words=[1])
       .edit_pla(1, cells=[{"plane":"or","column":0,"row":0,"value":True}])
       .add_wire(*points).add_raw_wire(*points).add_polyline(points).add_raw_polyline(points)
       .remove_wire(target=1).connect_ports(*ports).connect_net(ports)
       .disconnect_net(1, endpoints=ports).reroute_nets(1, components=[{"id":2}])
       .synthesize_circuit(name="Synth", inputs=["A"], outputs=["Y"], table={"Y":"10"})
       .append({"op":"connect_nets","circuit":1,"nets":[{"endpoints":ports}],"quality":"tidy"})
       .route_nets(1, [{"endpoints":ports}]).layout_circuit(1, wire_action="clear")
       .set_appearance().update_appearance(materialize_default=True, bindings=[
           {"pin":{"id":1}, "position":[100,110]}, {"pin":{"id":3}, "position":[160,110]}
       ]).reset_appearance()
       .extract_subcircuit("Child", [{"id":2}], appearance={"kind":"default"})
       .auto_partition(1, groups=[{"name":"Child","components":[{"id":2}],"appearance":{}}]).ops)
assert {op["op"] for op in ops} == rust
plans = set()
with s.Client(sys.argv[1], root=".") as client, client.create("plan.lrs") as project:
    with project.edit() as batch:
        sheet = batch.circuit(1)
        a = sheet.add("Pin", (0, 0), label="A")
        gate = sheet.add("NOT Gate", (200, 0))
        y = sheet.add("Pin", (400, 0), output=True, facing="west", label="Y")
        sheet.connect(a[0], gate[1])
        sheet.connect(gate[0], y[0])
    before = project.snapshot()
    for op in ops:
        builder = s.PatchBuilder().append(op)
        try:
            plan = project.call("project_plan", op=op)
        except s.CliError as error:
            assert error.code == "invalid_edit" and error.details["field_path"] == "op", (op, error, error.details)
            try:
                builder.pop_plan()
            except ValueError:
                continue
            raise AssertionError(op)
        assert plan["proposal"]["op"] == builder.pop_plan()["op"] == op["op"]
        plans.add(op["op"])
    assert project.snapshot() == before
    columns = {"Y":[1,"0"]}
    synthesis = s.PatchBuilder().synthesize_circuit(name="Synth", alias="cell",
        inputs=["A"], outputs=["Y"], table=columns, form="pos", basis="nand", style="compact")
    columns["Y"].clear()
    plan = project.plan(synthesis.pop_plan(), inspect=["netlist","check"])
    assert plan["proposal"]["outputs"][0]["expression"] == "~A"
    assert plan["proposal"]["style"] == "compact"
    assert plan["check"]["summary"]["errors"] == 0 and len(plan["netlist"]["circuits"]) == 2
    with project.edit(dry_run=True, guard={"revision":plan["base_revision"]}) as batch:
        batch.patch.append(plan["resolved_op"])
        batch.circuit("cell").synthesize(replace=True, inputs=["A"], outputs=["Y"], expressions={"Y":"A"})
    created, rebuilt = batch.result["changes"]
    assert created == plan["proposal"] and rebuilt["replaced"]
    assert rebuilt["inputs"][0]["agent_id"] == created["inputs"][0]["agent_id"]
    assert rebuilt["outputs"][0]["expression"] == "A" and "form" not in rebuilt
    assert project.snapshot() == before
    for by_port in (False, True):
        low = s.PatchBuilder()
        sheet = s.CircuitBuilder(low, 1)
        gate = sheet.component(2)
        if by_port:
            sheet.disconnect_net(endpoints=[gate["in0"]])
        else:
            sheet.disconnect_net(components=[gate])
        review = project.plan(low.pop_plan(), inspect=["diff","check","metrics"])
        assert len(review["proposal"]["removed_wires"]) == (1 if by_port else 2)
        assert project.patch([review["resolved_op"]], dry_run=True)["diff"] == review["diff"]
    with project.edit(dry_run=True) as batch:
        sheet = batch.circuit(1)
        gate = sheet.component(2)
        moves = [{"target":gate, "position":s.place(x=gate.x+40, y=80), "facing":"south"}]
        sheet.reroute_nets(moves=moves, net_overrides=[
            {"endpoint":gate["in0"], "hard_limits":{"max_crossings":0}}
        ], policy=s.RoutingPolicy(preset="low_crossing"), explain=True)
        moves.clear()
    change = batch.result["changes"][0]
    assert change["op"] == "reroute_nets" and change["rerouted_nets"] == 2
    assert change["moved_components"][0]["position"] == [240,80]
    assert change["nets"][0]["explanation"]["policy"]["preset"] == "low_crossing"
    assert batch.changes_for(gate, roles=("write",)) == [change]
    assert project.snapshot() == before
assert tags(s.PlanOp) == plans, tags(s.PlanOp) ^ plans
"#])
        .arg(BIN)
        .args(wire_names::<slew_cli::ProjectOp>(Some("op")))
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let positive = r#"import slew as s
import json
from typing import cast
def instruments(p:s.PatchBuilder, c:s.CircuitBuilder, sim:s.Simulation)->None:
    select:s.BitSliceProperties={"input_bits":32,"bits":8,"lsb":24}
    gate:s.ReductionGateProperties={"op":"xor","bits":8}
    reset:s.ResetPulseProperties={"ticks":16,"active_high":False}
    bar:s.LedBarProperties={"bit_order":"lsb_first","bits":8}
    display:s.HexDisplayProperties={"digits":8,"show_dp":False}
    bp:s.BreakpointProperties={"mode":"assert_equal","bits":32,"message":"Bus mismatch"}
    note:s.CalloutProperties={"dx":-40,"dy":20,"elbow":"vh","arrow":"both"}
    p.add_bit_slice((0,0),**select).add_reduction_gate((100,0),**gate)
    p.add_reset_pulse((0,50),**reset).add_led_bar((100,50),**bar)
    p.add_breakpoint((0,100),**bp).add_callout((100,100),**note)
    p.add_hex_display((0,200),**display)
    c.add("Hex Display",(0,0),properties={"digits":8,"show_dp":False})
    c.add("Hex Display",(0,100),properties=display)
    slice_ref:s.ComponentRef=c.add_bit_slice((0,0),lsb=2)
    c.add_reduction_gate((0,0),op="nand")
    c.add_led_bar((0,0),bit_order="msb_first")
    c.add_hex_display((0,0),digits=4)
    c.add_callout((0,0),elbow="hv",arrow="none")
    c.add_reset_pulse((0,0),active_high=True)
    c.add_breakpoint((0,0),mode="trigger")
    tr:s.ControlResult=sim.trigger_reset_pulse({"label":"Boot","path":[1]})
    run:s.SimRunResult=sim.run(ticks=10,stop_on_breakpoint=True)
    reason:str=run["stop_reason"]
    hits:list[s.BreakpointHit]=tr["breakpoint_hits"]+sim.tick()["breakpoint_hits"]+sim.step()["breakpoint_hits"]+run["breakpoint_hits"]
    sample:s.SignalValue=hits[0]["actual"]
    remaining:int=sim.state()["reset_pulse_remaining"]["1"]
    sim.test([s.step.trigger_reset_pulse("Unit/Boot")])
def author(p:s.PatchBuilder, source:s.PortRef, target:s.Endpoint)->None:
    color:s.Color = (10, 20, 30, 40)
    rgb:s.RGB = s.color_rgb(color)
    rgba:s.RGBA = s.color_rgba(rgb, 42)
    point:s.Point = s.snap_point((0.5, s.snap_coord(15)), 5)
    p.add_text(point, "control", color=rgb).add_text((20, 20), "bus", color=rgba)
    p.add_frame(point, width=360, height=200, color=rgba, fill_alpha=0, font={"italic":True})
    p.add_frame((10,20), label="Stage", color='#102AFC')
    p.update_component({"width":320,"height":100,"fill_alpha":63},target="stage")
    parts:list[s.BusSlice | tuple[int,int]] = [s.BusSlice(24,8,"top"), (0,24)]
    split:s.BusHandle = p.split_bus(point,width=32,slices=parts,alias="src")
    join = p.pack_bus((200,0),width=32,slices=parts,facing="west")
    p.connect_ports(split.branches["top"], join.branches[0])
    d:s.NetDomain = p.net_domain()
    d.register("Wr",32,source,sinks=[split.combined])
    d.sink("Wr",target,width=32)
    info:s.NetSummary = d.summary()["Wr"]
    count:int = info["tunnels"]
    d.emit()
def byte_lanes(sim:s.Simulation, target:s.ByAgentId)->None:
    ram = s.ByteLaneRam(["lo",2,{"label":"hi"},target],path=["CPU",7])
    value:int = ram.read_u32(sim,0)
    steps:list[s.AssertMemoryOp] = ram.assert_u32_steps(4,value)
    sim.batch([{"steps":steps}])
    a,b,c,d = ram.write_u32_words([value,0xFFFFFFFF])
    sim.memory_write(a,label="lo")
    key:s.KeyboardSpecialKey = "ArrowRight"
    ctrl:s.KeyboardCtrlKey = "C"
    sim.plugin_action("input",s.keyboard_text("a"),id=1)
    actions:list[s.TestStep] = [s.step.plugin_action(1,"input",s.keyboard_special(key)),
                              s.step.plugin_action(1,"input",s.keyboard_ctrl(ctrl))]
def libraries(client:s.Client,project:s.Project,sheet:s.CircuitBuilder)->None:
    available:s.LibraryCatalog=client.library_catalog("circuit")
    catalog:s.LibraryCatalog=project.library_catalog("plugin")
    for entry in available["libraries"]:
        if entry["kind"]=="circuit":
            count:int=entry["circuits"][0]["pin_count"]
    added:s.LibraryAddResult=project.add_library("cells.lrs",circuits=["CPU"],guard={"revision":0})
    source:s.ImportedCircuit=added["circuits"][0]
    changed:s.LibraryUpdates=project.check_library_updates("cells")
    preview:s.LibraryUpdatePreview=project.update_library("cells",dry_run=True)["preview"]
    contact:s.LibraryParentContact=preview["circuits"][0]["parent_contacts"][0]
    detached:s.LibraryDetachResult=project.detach_library(source["agent_id"])
    sheet.set_visibility("public")
    patch:s.PatchOp={"op":"set_circuit_visibility","owner_agent_id":"tag","visibility":"private"}
    project.patch(s.PatchBuilder().set_circuit_visibility("private",1))
    bundle:s.BundleExportResult=project.export_bundle("chip.lrsb",include_library_sources=True)
    report:s.BundleSummary=client.bundle_inspect(bundle["path"])
    result:s.BundleImportResult=client.import_bundle(bundle["path"],"out",mode="global",store_dir="lib")
    module:s.ImportedFile=result["wasm_modules"][0]
def inventory(project:s.Project)->None:
    deps:list[s.PluginDependency] = project.dependencies()
    for dep in deps:
        path:str | None = dep["path"]
        tools:list[str] = dep["tools"]
        if dep["status"] == "missing": print(dep.get("error"))
def render_findings(project:s.Project, blocker:s.RouteBlocker, zone:s.KeepoutRect)->None:
    box:s.HighlightBox={"bounds":zone,"label":"reserved"}
    if "bounds" in blocker and blocker["bounds"] is not None: box={"bounds":blocker["bounds"]}
    endpoint:s.RenderEndpoint={"agent_id":"c-example","port":"io"}
    focus:s.RenderFocus={"components":[{"id":1}],"endpoints":[endpoint],"diagnostics":True,"region":((0,0),(4.5,6))}
    kinds:list[s.LayoutOverlayKind]=["label_overlaps","wire_label_collisions","crossing_points"]
    overlays:s.RenderOverlays={"layout":kinds,"labels":"measured","electrical":True,"electrical_scope":"hierarchy",
        "highlight_boxes":[box],"highlight_nets":[{"id":1,"port":0}],"highlight_components":[{"agent_id":"c-example"}]}
    window:s.MemoryView={"target":{"id":1},"address":0}
    frame:s.RenderResult=project.render("focus.png",focus=focus,overlays=overlays,memory_views=[window],
        show_values=False, inspect_visuals=True)
    if "overlay_electrical_scope" in frame: scope:s.CheckScope=frame["overlay_electrical_scope"]
    if "visual_inspection" in frame:
        visual:s.VisualInspection=frame["visual_inspection"]
        hit:s.WireTextCollision=visual["wire_text_collisions"][0]
        x:float=hit["from"][0]
    if "visible_overlay_counts" in frame:
        visible:s.OverlayCounts=frame["visible_overlay_counts"]
    if "omitted_overlays" in frame: omitted:int=frame["omitted_overlays"]
    if "clipped_captions" in frame: clipped:int=frame["clipped_captions"]
    left:float=frame["world_viewport"][0][0]
    if "overlay_counts" in frame:
        counts:s.OverlayCounts=frame["overlay_counts"]
        errors:int=counts["electrical_errors"]
        total:int=counts["total"]
    project.render("again.png",focus={"region":frame["world_viewport"]})
def join_nets(net:s.NetInfo, metric:s.LongestNetMetric)->bool:
    return s.net_id(net)==s.net_id(metric)
def inspect_document(project:s.Project, detail:s.SnapshotDetail)->None:
    savepoint:s.ProjectCheckpointResult=project.checkpoint("baseline")
    listing:s.ProjectCheckpointsResult=project.checkpoints()
    entry:s.ProjectCheckpointInfo=listing["checkpoints"][0]
    revision:int=entry["saved_revision"]
    query:s.NeighborhoodQuery={"targets":[{"id":1},{"agent_id":"c-example"}],"hops":2,"include_tunnels":False}
    page:s.SummaryProjectSnapshot=project.snapshot(1, detail="summary", neighborhood=query,
        region=((0,0),(400,200)), kinds=["Pin"], label_contains="data")
    c:s.SummaryComponentSnapshot=page["circuits"][0]["components"][0]
    if "plugin" in c: tool:str=c["plugin"]["tool"]
    count:int=page["circuits"][0]["matched_components"]
    full:s.ProjectSnapshot=project.snapshot(1)
    ports:list[s.PortSnapshot]=full["circuits"][0]["components"][0]["ports"]
    dynamic:s.ProjectSnapshot|s.TopologyProjectSnapshot|s.SummaryProjectSnapshot=project.snapshot(detail=detail)
    topo:s.TopologyProjectSnapshot=project.snapshot(1,detail="topology")
    contacts:list[s.PortSnapshot]=topo["circuits"][0]["components"][0]["ports"]
    selector:s.TargetDict={"label":"PC","kind":"Pin"}
    target:s.Watch=selector
    catalog:s.ComponentCatalogResult=project.catalog(kind="RAM",compact=True)
    register:s.CatalogKind=project.client.catalog("Register",compact=True)["kinds"][0]
    if "conditional_ports" in register: cases:list[s.ConditionalPorts]=register["conditional_ports"]
    for diagnostic in project.check(detail="ports")["diagnostics"]:
        if "release_controls" in diagnostic:
            ctrl:s.ReleaseControl=diagnostic["release_controls"][0]
            enabled:bool=ctrl["constant_enabled"]
    nets=project.netlist(1, components=query["targets"], hops=1, include_wires=True, include_bits=True)["circuits"][0]
    if "total_nets" in nets: total:int=nets["total_nets"]
    result:s.ProjectRestoreResult=project.restore(savepoint["checkpoint_id"],guard={"revision":revision})
def typed_evidence(tool:s.PluginToolMetadata, net:s.CircuitNetlist, error:s.TestFailure)->None:
    if "keyboard" in tool:
        keys:list[str]=tool["keyboard"]["keys"]
    prop=tool["properties"]["capacity"]
    if prop["type"]=="integer":
        limit:int=prop["maximum"]
    if "aliases" in net:
        member:s.NetBit=net["aliases"][0]["members"][0]
    if "explanation_error" in error:
        reason:s.ErrorInfo=error["explanation_error"]
    assertion:s.TestStep=error["assertion"]
p=s.PatchBuilder(owner=s.AgentId("k-example"))
checked:s.PatchOp={"op":"add_polyline","circuit":1,"points":[(0,0),(20,10)],"corner":"hv","contacts":[{"wire":{"id":1},"at":(0,0)}]}
p.add_wire((0,0),(10,0),contacts=[{"endpoint":{"id":1,"port":0},"at":(0,0)}])
p.add_raw_polyline([(0,0),(10,0)])
p.connect_net([],tap_search="bounded",policy={"tunnel_policy":"blocked"})
failure:s.PlacementFailure|None=s.CliError("placement_blocked","").placement_details()
p.move_component((10,20),target={"id":1},owner="cell")
p.add_component("Subcircuit",(0,0),child=1)
p.write_rom(1,address=0,mode="overlay",words=(1,"0x2"))
p.write_rom({"label":"rom"},address=0,mode="replace",hex_path="table.hex")
p.edit_pla(2,cells=({"plane":"and","column":0,"row":0,"value":"direct"},{"plane":"or","column":0,"row":0,"value":True}))
p.route_nets(1,[{"endpoints":[{"id":1,"port":0},{"label":"Output","port":"in"}]}],policy={"preset":"balanced"})
zone:s.KeepoutRect=((20,40),(90,70))
lanes:s.RouteBundle={"axis":"vertical","coordinate":120,"mode":"manhattan","pitch":-20,"nets":[{"endpoints":[{"id":1,"port":0},{"id":2,"port":0}],"style":"wire"}]}
routing:s.RouteNetsOp={"op":"route_nets","circuit":1,"bundles":[lanes],"avoid_labels":"estimated","keepouts":[zone]}
p.route_nets(1,bundles=[lanes],avoid_labels="measured").append(routing)
p.route_nets(1,[],bundles=[lanes],policy=s.RoutingPolicy(keepouts=[zone],avoid_labels="estimated"))
align:s.AlignConstraint={"members":[{"id":1},{"alias":"q"}],"axis":"x","edge":"min"}
dist:s.DistributeConstraint={"members":[{"id":1},{"alias":"q"}],"axis":"y","spacing":60,"mode":"pitch"}
p.layout_circuit(1,align=[align],distribute=[dist],avoid_labels="none",keepouts=[zone])
p.connect_net([],keepouts=[zone]).reroute_nets(1,components=[{"id":1}],avoid_labels="measured")
def relative(sheet:s.CircuitBuilder,project:s.Project,outcome:s.RouteOutcome)->None:
    x,y=sheet.component(1),sheet.component(2)
    sheet.layout(align=[{"axis":"x","members":[x,y]}],distribute=[{"axis":"y","members":[x,y],"spacing":80,"mode":"gap"}],avoid_labels="measured")
    sheet.route_nets(bundles=[{"axis":"horizontal","coordinate":90,"nets":[[x[0],y[0]],s.NetSpec([x[1],y[1]])]}],keepouts=[zone])
    sheet.route_nets([[x[0],y[0]]],bundles=[lanes])
    sheet.reroute_nets(components=[x],avoid_labels="estimated",keepouts=[zone])
    project.plan(routing)
    if "lane_coordinate" in outcome: coord:int=outcome["lane_coordinate"]
disconnect:s.DisconnectNetOp={"op":"disconnect_net","circuit_agent_id":"k-example","endpoints":[{"component":{"alias":"a"},"port":"io"}]}
move:s.RerouteMove={"target":{"id":2},"position":{"x":{"of":{"id":1},"feature":"anchor","delta":200},"y":80},"facing":"north"}
reroute:s.RerouteNetsOp={"op":"reroute_nets","circuit_alias":"sheet","moves":[move],"net_overrides":[{"endpoint":{"id":1,"port":0},"waypoints":[[60,80]]}]}
p.append(disconnect).append(reroute).disconnect_net(1,components=[{"id":2}]).reroute_nets(1,moves=[move],order="optimized")
create:s.SynthesizeCircuitOp={"op":"synthesize_circuit","name":"X","alias":"x","inputs":["A"],"outputs":["F"],"table":{"F":[0,"-"]},"form":"pos"}
rebuild:s.PlanOp={"op":"synthesize_circuit","circuit_agent_id":"k-example","replace":True,"inputs":["A"],"outputs":["F"],"expressions":{"F":"~A"}}
p.append(create).synthesize_circuit(name="Child",inputs=["A"],outputs=["Y"],table={"Y":[1,"0"]},basis="nand",form="sop",style="compact")
p.synthesize_circuit(owner="x",replace=True,inputs=["A"],outputs=["F"],expressions={"F":"A"},two_input_only=True)
def synthesis(project:s.Project, sheet:s.CircuitBuilder, change:s.PatchChange)->None:
    sheet.synthesize(replace=True,inputs=["A"],outputs=["F"],table={"F":"01"})
    sheet.synthesize(replace=True,inputs=["A"],outputs=["F"],expressions={"F":"~A"},style="standard")
    plan=project.plan(create,inspect=["netlist"])
    if "resolved_op" in plan: p.append(plan["resolved_op"])
    if "netlist" in plan: net:s.NetlistResult=plan["netlist"]
    if change["op"]=="synthesize_circuit":
        output:s.SynthesisOutput=change["outputs"][0]
        count:int=change["counts"]["gates"]
        if "form" in change: form:s.SynthesisForm=change["form"]
def selective(project:s.Project, sheet:s.CircuitBuilder, change:s.PatchChange)->None:
    gate=sheet.component(2)
    sheet.disconnect_net(endpoints=[gate[0]])
    guide=s.RouteGuide(trunk=s.via_x(100))
    override:s.SheetNetOverride={"endpoint":gate[0],"guide":guide}
    sheet.reroute_nets(components=[gate],net_overrides=[override,{"endpoint":gate[1],"trunk":s.via_y(50)}])
    sheet.connect(gate[0],gate[1],guide=guide)
    sheet.route_nets([s.NetSpec([gate[0],gate[1]],guide=guide)])
    p.reroute_nets(1,components=[{"id":2}],net_overrides=[{"endpoint":{"id":2,"port":0},"trunk":s.via_y(40)}])
    sheet.reroute_nets(moves=[{"target":gate,"position":s.place(x=gate.x+100,y=0),"facing":"south"}],net_overrides=[{"endpoint":gate[0],"style":"wire"}])
    plan=project.plan(reroute,inspect=["diff","check","metrics"])
    if "resolved_op" in plan: p.append(plan["resolved_op"])
    if change["op"]=="disconnect_net":
        group:s.AffectedEndpoints=s.affected_net_endpoints(change)[0]
        p.connect_net(group["endpoints"])
        kept:s.RetainedAbutment=group["retained_abutments"][0]
        wire:s.WireSnapshot=change["removed_wires"][0]
    if change["op"]=="reroute_nets":
        placement:s.ReroutePlacement=change["moved_components"][0]
        outcome:s.ReroutedNet=change["nets"][0]
        summary:s.RouteSummary=change["summary"]
        added:int=summary["dangling_ends_added"]
        new_ends:list[s.DanglingWireEnd]=outcome["new_dangling_ends"]
        op_ends:list[s.DanglingWireEnd]=change["new_dangling_ends"]
    sheet.route_nets([s.NetSpec([gate[0],gate[1]],forbid_dangling=True)],forbid_dangling=False)
    policy=s.RoutingPolicy(quality="tidy",label_policy="soft",avoid_labels="measured")
    sheet.connect_nets([s.NetSpec([gate[0],gate[1]])],policy=policy,forbid_unrelated_label_hits=True)
    sheet.connect_net([gate[0],gate[1]],quality="tidy",label_policy="hard",avoid_labels="estimated")
    sheet.reroute_nets(components=[gate],quality="legacy")
    sheet.connect(gate[0],gate[1],policy=s.RoutingPolicy(forbid_dangling=True))
    sheet.reroute_nets(components=[gate],forbid_dangling=True,net_overrides=[{"endpoint":gate[0],"forbid_dangling":False}])
def stub_failure(error:s.CliError)->None:
    if "stub" in error.details:
        stub:s.StubSummary=error.details["stub"]
        status:s.StubStatus=stub["directions"]["north"]
        dirs:list[s.Facing]=stub["free_directions"]
    if "dangling_ends" in error.details:
        end:s.DanglingWireEnd=error.details["dangling_ends"][0]
p.update_appearance(1,bindings=[{"pin":{"alias":"in"},"position":(0,10)}],materialize_default=True)
standard:s.PatchOp={"op":"update_appearance","circuit":1,"bindings":[{"pin":{"id":1},"position":[100,110]}]}
regen:s.PlanOp={"op":"set_appearance","id":1,"replace_artwork":True,"require_all_pins":False}
bind:s.PlanOp={"op":"update_appearance","alias":"cell","materialize_default":True,"bindings":[]}
p.reset_appearance(1)
infer:s.PlanOp={"op":"auto_partition","circuit":1,"appearance":{"kind":"default"},"eligibility":{"include":[{"id":1}],"exclude_kinds":["Button"]},"policy":{"subcircuits":{"max_external_ports":2}}}
manual:s.PatchOp={"op":"auto_partition","circuit":1,"groups":[{"name":"A","components":[{"id":1}],"appearance":{}}]}
p.extract_subcircuit("Box",[{"id":2}],appearance={"kind":"default"},boundaries=[{"endpoint":{"id":1,"port":0},"bits":1,"output":True}])
def verification(sim:s.Simulation, preview:bool)->None:
    tp:s.TruthTablePlan=sim.truth_table(strategy="binary",plan_only=True,max_rows=10)
    rows:s.TruthTableResult=sim.truth_table(strategy="vectors",vectors=[{"A":"X"}],max_evaluated=4)
    count:int=rows["returned_rows"]
    plan:s.EquivalencePlan=sim.equivalence("A","B",match="order",plan_only=True)
    budget:bool=plan["within_work_budget"]
    mode:s.PinMatchMode=plan["match"]
    pair:s.PinPairing=plan["pairings"]["outputs"][0]
    pins:int=pair["id_a"]
    proof:s.EquivalenceResult=sim.equivalence("A","B",match="explicit",pin_map={"inputs":{"A":1},"outputs":{"B":"Q"}},strategy="sampled",samples=1,seed=7,four_state_corners=True)
    counts:s.VectorCounts=proof["vector_counts"]
    explicit:int=counts["explicit_vectors"]
    diff:s.OutputDifference=proof["counterexamples"][0]["differences"][0]
    bits:list[int]=diff["bit_indices"]
    choice=sim.equivalence("A","B",plan_only=preview)
    if choice["plan_only"] is False:
        ok:bool=choice["equivalent"]
def history(sim:s.Simulation)->None:
    config:s.CaptureConfig={"window":4,"watch":[{"id":2,"port":"q","alias":"count"}],"scope":"subtree","abnormal_changes":True,"edge_summary":True,"max_edges":64,"include_table":True}
    opts:s.ExplanationOptions={"history":"recent","selection":"first_unmatched_leaf","detail":"summary"}
    sim.open(capture=config)
    run=sim.run(1,capture=config)
    if "capture" in run:
        summary:s.CaptureSummary=run["capture"]
        change:s.AbnormalChange=summary["abnormal_changes"][0]
        issue:s.SignalIssueKind=change["issue"]
        if "edge_summary" in summary:
            edges:s.EdgeSummary=summary["edge_summary"]
            event:s.EdgeEvent=edges["events"][0]
            edge:s.SignalEdge=event["changes"][0]
            signal:s.EdgeSignalSummary=edges["signals"][edge["signal"]]
            final:str=signal["final"]
            display:str=signal["display_name"]
            initial_tick:int=edges["initial_stamp"]["tick"]
            count:int=edges["retained_edges"]+edges["dropped_edges"]
            if "table" in edges:
                table:str=edges["table"]
    short:s.SignalExplanationSummary=sim.explain(1,detail="summary",history="recent")
    stop:s.ExplanationBoundary=short["boundaries"][0]
    finding:s.ExplanationFinding=short["findings"][0]
    total:int=short["node_count"]+short["edge_count"]
    if "suggested_budget" in short:
        budget:s.SuggestedBudget=short["suggested_budget"]
        sim.explain(1,detail="full",max_nodes=budget["max_nodes"],max_depth=budget["max_depth"])
    graph=sim.explain(1,history="recent")
    boundary:s.ExplanationStop|None=graph["nodes"][0]["stop"]
    if "history" in graph:
        evidence:s.ExplanationHistory=graph["history"]
        transition:s.HistoryTransition=evidence["related_transitions"][0]
        ids:list[int]=transition["node_ids"]
    steps=[s.step.assert_signal(1,"is_known")]
    sim.test(steps,capture=config,explain_on_failure=opts)
    sim.batch([{"steps":steps,"capture":config}],capture=config,explain_on_failure=opts)
def observe(sim:s.Simulation, error:s.CliError)->None:
    query:s.ObserveRequest={"issues":["x","e"],"scope":"subtree","limit":2}
    scope:s.StateScope="selected"
    state=sim.state(observe=query,report=True)
    if "observation" in state:
        page:s.ObservationPage=state["observation"]
        if "next_cursor" in page:
            query["cursor"]=page["next_cursor"]
    run=sim.run(1,until={"op":"changed","target":1},require_match=False,include_state=True,state_scope=scope)
    report:s.ExecutionReport=run["report"]
    if "matched_condition" in run:
        condition:s.Condition=run["matched_condition"]
    for fault in [run["fault"],state["fault"],sim.checkpoint()["fault"],error.details.get("fault")]:
        if fault is not None:
            reason:s.FaultReason=fault["reason"]
            path:list[int]=fault["path"]
            if "component" in fault:
                component:int=fault["component"]
    if "deadline" in error.details:
        expired:bool=error.details["deadline"]["expired"]
    test:s.SimTestResult=sim.test([s.step.run(0,until={"op":"changed","target":1})],report=True)
def layout(project:s.Project,client:s.Client)->None:
    mode:s.LabelMode="measured"
    geom:s.ComponentGeometry=client.geometry("Text",labels=mode)
    source:s.LabelSource=project.geometry(circuit=1,labels="estimated")["label_source"]
    metrics:s.MetricsResult=project.metrics(1,nets="all",sort="wire_length",labels=mode,net_limit=3)
    options:s.MetricsOptions={"labels":"measured","quality":True,"text_scope":"static","sort":"detour_ratio"}
    details=project.metrics(**options)
    batch=project.edit(inspect=["metrics"],metrics_options=options)
    measured=project.patch(batch.patch,dry_run=True,inspect=["metrics"],metrics_options=options)
    if "quality_samples" in details["circuits"][0]:
        sample:s.QualitySample=details["circuits"][0]["quality_samples"][0]
    query:s.MetricsQuery=metrics["query"]
    sort:s.NetSort=query["sort"]
    nets:s.NetSelection=query["nets"]
    circuit:s.CircuitMetrics=metrics["circuits"][0]
    ids:list[int]=circuit["nets"][0]["crossing_indices"]
    if "next_cursor" in circuit:
        page=project.metrics(1,net_cursor=circuit["next_cursor"],labels=mode)
    report:s.LayoutDiagnostics=circuit["layout"]
    hug:s.BoundaryHuggingWire=report["boundary_hugging_wires"][0]
    advisory:s.LayoutOverlayKind="boundary_hugging_wires"
    leg:s.CrossingLeg=report["crossing_points"][0]["legs"][0]
    if "labels" in report:
        labels:s.LabelReport=report["labels"]
        owner:s.LabelItem=labels["items"][0]
        if "resolved_fonts" in labels:
            families:list[str]=labels["resolved_fonts"]
    if "wire_label_collisions" in report:
        clipped:s.WireLabelCollision=report["wire_label_collisions"][0]
        start:list[int]=clipped["from"]
        relation:str=clipped["relation"]
    if "self_width_caption_collisions" in report:
        captions:int=report["self_width_caption_collisions"]
    if "label_overlaps" in report:
        overlap:s.LabelOverlap=report["label_overlaps"][0]
    plan=project.plan(regen,inspect=["metrics"])
    if "metrics" in plan:
        count:int=plan["metrics"]["circuits"][0]["nets_total"]
def electrical(project:s.Project,output:s.DriverWitness)->None:
    summary:s.CheckResult=project.check(circuit=1,scope="hierarchy",detail="all")
    tri:s.TriStateSummary=summary["tri_state_summary"]
    for group in tri["groups"]:
        classification:s.ReleaseClassification=group["classification"]
    for item in summary["diagnostics"]:
        if "root_sources" in item: roots:list[s.RootSource]=item["root_sources"]
    planned=project.plan(regen,inspect=["check"])
    if "check" in planned:
        candidate:s.CheckResult=planned["check"]
    scope:s.CheckScope=summary["scope"]
    release:s.ReleaseCapability=output["release_capability"]
    if "cycles" in summary:
        cycle:s.CycleWitness=summary["cycles"][0]
        hop:s.CycleHop=cycle["path"][0]
        end:s.CycleEndpoint=hop["from"]
        path:list[int]=end["instance_path"]
    if "boundaries" in summary:
        boundary:s.AnalysisBoundary=summary["boundaries"][0]
    if "coverage_gaps" in summary:
        gap:s.CoverageGap=summary["coverage_gaps"][0]
def review(plan:s.PlanResult)->None:
    if "resolved_op" in plan:
        p.append(plan["resolved_op"])
op:s.PatchOp={"op":"write_rom","circuit":1,"target":{"id":1},"words":[1],"mode":"replace","address":0}
plan:s.PlanOp={"op":"layout_circuit","owner_agent_id":"k-example","pinned":[{"alias":"in"}],
    "partial_columns":[{"index":3,"members":[{"id":2}]}],"lock_x":[{"id":2}],"text":"flow",
    "single_fanout":{"mode":"nearby_or_flow","offsets":[0,-10],"rotate":False},"connectivity":"none"}
p.layout_circuit(1, [], lock_y=[{"id":2}], single_fanout="flow", wire_action="clear")
sheet=s.CircuitBuilder(p,1)
component=sheet.component(1)
sheet.layout(config=s.LayoutConfig(lock_x=[component],text="header"),partial_columns=[{"index":1,"members":[component]}])
snapshot:tuple[s.PatchOp,...]=p.ops
result=cast(s.PatchResult,json.loads('{"identity":{"objects":[]},"changes":[]}'))
for obj in result["identity"]["objects"]:
    item: str=obj["agent_id"]
for change in result["changes"]:
    if change["op"]=="set_appearance":
        recipe:s.SymbolRecipe=change["recipe"]
        p.set_appearance(change["circuit"],**recipe,replace_artwork=True)
    if change["op"]=="update_appearance":
        fixed:bool=change["materialized_default"]
        side:s.Facing=change["slots"][0]["geometric_side"]
        edits:list[s.BindingChange]=change["binding_changes"]
    if change["op"]=="edit_pla":
        cells:list[s.PlaCell]=change["cells"]
    if change["op"]=="layout_circuit":
        distance:int=change["single_fanout"]["distance"]
        col:int|None=change["placements"][0]["inferred_column"]
        if "contact_changes" in change:
            wires:list[int]=change["contact_changes"][0]["wires"]
if "diff" in result:
    for delta in result["diff"]["fields"]:
        if delta["field"]=="rom_range":
            address:int=delta["start"]
        if delta["field"]=="binding":
            new_slot:list[int]|None=delta["after"]
        if delta["field"]=="artwork":
            art=delta["after"]
            if art is not None:
                for shape in art["shapes"]:
                    width:int=shape["paint"]["width"]
                    geo=shape["geometry"]
                    if "text" in geo:
                        title:str=geo["text"]["text"]
"#;
    let negative = r#"import slew as s
p=s.PatchBuilder()
p.add_bit_slice((0,0),lsb="4")
p.add_reduction_gate((0,0),op="plus")
p.add_reset_pulse((0,0),ticks="2")
p.add_led_bar((0,0),bit_order="descending")
p.add_breakpoint((0,0),mode="assert")
p.add_callout((0,0),elbow="diagonal")
p.add_callout((0,0),arrow="start")
p.add_hex_display((0,0),digits=9)
def bad_hex(c:s.CircuitBuilder)->None: c.add("Hex Display",(0,0),properties={"digits":0})
def bad_dots(c:s.CircuitBuilder)->None: c.add("Hex Display",(0,0),properties={"show_dp":1})
def bad_pulse(sim:s.Simulation)->None: sim.trigger_reset_pulse({"port":0})
def bad_hit(hit:s.BreakpointHit)->None: hit["mode"]="disabled"
p.set_circuit_visibility("internal")
def bad_mode(c:s.Client)->None: c.import_bundle("a.lrsb",".",mode="external")
def bad_kind(c:s.Client)->None: c.library_catalog("wasm")
def bad_frame(p:s.PatchBuilder)->None: p.add_frame((0,0),fill_alpha=0.5)
def bad_guard(p:s.Project)->None: p.update_library("cells",guard={"revision":"0"})
def bad_selection(p:s.Project)->None: p.add_library("cells.lrs",circuits=[1])
def bad_result(p:s.Project)->int: return p.export_bundle("a.lrsb")["path"]
bad_visibility:s.PatchOp={"op":"set_circuit_visibility","visibility":"public"}
s.color_rgb((0,0))
s.color_rgba((1,2,3),alpha="ff")
s.snap_coord("10")
s.snap_point((0.5,0.5),step=1.2)
p.add_text((0,0),"Bus",color=(0,0,1,"2"))
s.BusSlice("lo",0,4)
p.split_bus((0,0),width=32,slices=[(0,1,2)])
p.pack_bus((0,0),width=32,slices=[],facing="West")
def bad_branch(handle:s.BusHandle)->str: return handle.branches[0]
p.net_domain().register("Wr",1,{"alias":"x"})
p.net_domain().sink("Wr",{"id":1,"port":0},width="1")
def bad_net_summary(net:s.NetDomain)->str: return net.summary()["D"]["fanout"]
s.ByteLaneRam([1,2,3,{"alias":"bad"}])
s.ByteLaneRam([1,2,3,4],path=[None])
def bad_read(r:s.ByteLaneRam)->int: return r.read_u32(None,0)
def bad_expected(r:s.ByteLaneRam)->None: r.assert_u32_steps(1,"0xff")
s.ByteLaneRam.write_u32_words([0,"0"])
s.keyboard_text(b"keys")
s.keyboard_special("Return")
s.keyboard_ctrl("c")
s.keyboard_ctrl("Enter")
def bad_dependencies(p:s.Project)->str: return p.dependencies()[0]["tools"]
def bad_status(d:s.PluginDependency)->None: d["status"]="available"
def bad_source(d:s.PluginDependency)->None: print(d["manifest"])
def bad_focus(p:s.Project)->None: p.render("frame.png",focus={"components":[{"label":"A"}]})
def bad_overlays(p:s.Project)->None: p.render("frame.png",overlays={"layout":["crossings"]})
bad_render_port:s.RenderFocus={"endpoints":[{"alias":"x","port":0}]}
bad_render_net:s.RenderOverlays={"highlight_nets":[{"id":1}]}
bad_render_labels:s.RenderOverlays={"labels":"exact"}
bad_render_box:s.HighlightBox={"label":"no bounds"}
bad_render_region:s.RenderFocus={"region":(1,2)}
bad_render_mode:s.RenderOverlays={"electrical":"yes"}
def bad_render_count(c:s.OverlayCounts)->str: return c["highlight_nets"]
def bad_render_world(r:s.RenderResult)->int: return r["world_viewport"][0][0]
def bad_detail(project:s.Project)->None: project.snapshot(detail="tiny")
def bad_topology(project:s.Project)->None: print(project.snapshot(detail="topology")["circuits"][0]["components"][0]["property_schema"])
def bad_catalog(project:s.Project)->None: project.catalog(kind="RAM",compact="true")
def bad_tie(ctrl:s.ReleaseControl)->str: return ctrl["constant_enabled"]
bad_kind:s.TargetDict={"label":"PC","kind":1}
def bad_disconnect(change:s.RerouteNetsChange)->None: s.affected_net_endpoints(change)
def bad_override(port:s.PortRef)->s.SheetNetOverride: return {"endpoint":port,"trunk":42}
bad_guide:s.RouteGuide={"trunk":{"z":0}}
p.synthesize_circuit(name="X",inputs=["A"],outputs=["Y"],table={"Y":"01"},style="tiny")
def bad_summary(project:s.Project)->None: print(project.snapshot(detail="summary")["circuits"][0]["components"][0]["ports"])
def bad_region(project:s.Project)->None: project.snapshot(region=(1,2))
def bad_checkpoint(project:s.Project)->None: project.checkpoint(label=2)
def bad_restore(project:s.Project)->None: project.restore("x",guard={"revision":"old"})
def bad_list(project:s.Project)->str: return project.checkpoints()["total_bytes"]
def bad_components(project:s.Project)->None: project.netlist(1,components=[{"alias":"test"}])
def bad_hops(project:s.Project)->None: project.netlist(1,components=[{"id":2}],hops="far")
bad_neighborhood:s.NeighborhoodQuery={"hops":2}
bad_target:s.NeighborhoodQuery={"targets":[{"label":"A"}]}
bad_tunnels:s.NeighborhoodQuery={"targets":[{"id":1}],"include_tunnels":1}
def bad_plugin(t:s.PluginToolInfo)->None: print(t["properties"])
def bad_scope(scope:s.NetlistScope)->int: return scope["ids"]
def bad_alias(a:s.BitAlias)->str: return a["members"][0]["net_id"]
def bad_error(e:s.ErrorInfo)->int: return e["code"]
def auto_match(sim:s.Simulation)->None: sim.equivalence("A","B",match="auto")
def bad_strategy(sim:s.Simulation)->None: sim.equivalence("A","B",strategy="exhaustive")
def sampled_table(sim:s.Simulation)->None: sim.truth_table(strategy="sampled")
def stale_table(sim:s.Simulation)->None: sim.truth_table(limit=4)
def wrong_plan(sim:s.Simulation)->None: print(sim.truth_table(plan_only=True)["rows"])
def wrong_proof(sim:s.Simulation)->None: print(sim.equivalence("A","B",plan_only=True)["proof"])
def wrong_vectors(sim:s.Simulation)->None: sim.equivalence("A","B",strategy="vectors",vectors=[{"A":None}])
def bad_pair(e:s.EquivalenceResult)->str: return e["pairings"]["inputs"][0]["id_b"]
def bad_bits(v:s.Replay)->str: return v["differences"][0]["bit_indices"][0]
def bad_counts(p:s.EquivalencePlan)->str: return p["planned_vectors"]["samples"]
bad_capture:s.CaptureConfig={"watch":[{"port":None}]}
bad_alias:s.CaptureConfig={"watch":[{"id":1,"alias":None}]}
bad_plain_alias:s.SignalTarget={"id":1,"alias":"test"}
def bad_name(sg:s.EdgeSignalSummary)->int: return sg["display_name"]
def bad_memory(p:s.Project)->None: p.render("frame.png",memory_views=[{"target":{"id":1},"address":"0"}])
bad_ram:s.MemoryView={"target":{"label":"RAM"},"address":0}
def bad_visible(r:s.RenderResult)->str: return r["visible_overlay_counts"]["total"]
def bad_clipped(r:s.RenderResult)->str: return r["clipped_captions"]
def bad_omitted(r:s.RenderResult)->str: return r["omitted_overlays"]
def bad_id(n:s.NetEndpoint)->int: return s.net_id(n)
def bad_explain(sim:s.Simulation)->None: sim.explain(1,detail="tiny")
def summary_graph(sim:s.Simulation)->None: print(sim.explain(1,detail="summary")["nodes"])
def full_graph(sim:s.Simulation)->None: print(sim.explain(1)["boundaries"])
bad_opts:s.ExplanationOptions={"detail":"compact"}
def bad_finding(f:s.ExplanationFinding)->None: f["finding"]="other"
def bad_values(b:s.ExplanationBoundary)->None: b["resolved_values"]=["bad"]
bad_budget:s.SuggestedBudget={"max_depth":4}
bad_scan:s.CaptureConfig={"scope":"all"}
bad_changes:s.CaptureConfig={"abnormal_changes":1}
bad_edges:s.CaptureConfig={"edge_summary":1}
bad_max_edges:s.CaptureConfig={"max_edges":None}
bad_table:s.CaptureConfig={"include_table":"yes"}
def wrong_summary(c:s.CaptureSummary)->None: c["edge_summary"]=True
def wrong_event(e:s.EdgeEvent)->str: return e["step"]
def wrong_edge(e:s.SignalEdge)->None: e["before"]=None
def wrong_signal(sg:s.EdgeSignalSummary)->int: return sg["final"]
def wrong_table(e:s.EdgeSummary)->None: e["table"]=None
bad_selection:s.ExplanationOptions={"selection":"auto"}
def bad_history(sim:s.Simulation)->None: sim.explain(1,history="full")
def bad_boundary(n:s.ExplanationNode)->None: n["stop"]="other"
def bad_evidence(h:s.ExplanationHistory)->None: h["evidence"]="cause"
def bad_transition(t:s.HistoryTransition)->str: return t["node_ids"][0]
def bad_issues(change:s.AbnormalChange)->int: return change["issue"]
bad_observe:s.ObserveRequest={"issues":["x"],"offset":1}
bad_filter:s.ObserveRequest={"issues":["unknown"]}
bad_page:s.ObservationPage={"limit":1,"returned":1,"truncated":False,"next_cursor":None}
def stale(s:s.Simulation)->None: s.state(observe={"issues":["x"],"cursor":1})
def wrong_scope(sim:s.Simulation)->None: sim.run(1,include_state=True,state_scope="child")
def timeout(sim:s.Simulation)->None: sim.run(1,until={"op":"changed","target":1},require_match="no")
def old_error(state:s.SimStateResult)->None: print(state["error"])
def old_failure(state:s.SimRunResult)->None: print(state["failure"])
def old_saved(saved:s.CheckpointResult)->None: print(saved["failure"])
def bad_pending(report:s.ExecutionReport)->str: return report["pending"]
def bad_reason(fault:s.RuntimeFault)->int: return fault["reason"]
def bad_path(fault:s.RuntimeFault)->str: return fault["path"][0]
def bad_condition(run:s.SimRunResult)->None: print(run["matched_condition"])
def bad_sort(p:s.Project)->None: p.metrics(sort="length")
def bad_scope(p:s.Project)->None: p.metrics(text_scope="all")
def bad_quality(p:s.Project)->None: p.metrics(quality="tidy")
bad_routing=s.RoutingPolicy(quality=True)
bad_label_policy:s.RoutingOptions={"label_policy":"optional"}
def bad_candidate(p:s.Project)->None: p.patch([],metrics_options={"quality":1})
def bad_nets(p:s.Project)->None: p.metrics(nets="top")
def bad_labels(p:s.Project)->None: p.metrics(labels="exact")
def bad_geom(c:s.Client)->None: c.geometry("Pin",labels="ink")
def bad_limit(p:s.Project)->None: p.metrics(net_limit="1")
def bad_cursor(p:s.Project)->None: p.metrics(net_cursor=1)
def bad_leg(point:s.CrossingPoint)->str: return point["legs"][0]["net_id"]
def bad_wire(c:s.WireLabelCollision)->str: return c["from"][0]
def bad_source(g:s.ComponentGeometry)->s.LabelMode: return g["label_source"]
def bad_box(overlap:s.LabelOverlap)->str: return overlap["a"]["bounds"][0][0]
def bad_report(report:s.LabelReport)->int: return report["items"][0]["kind"]
def bad_query(r:s.MetricsResult)->int: return r["query"]["sort"]
bad_scope:s.CheckScope="all"
bad_detail:s.CheckDetail="nets"
def plan_inspect(project:s.Project,op:s.PlanOp)->None: project.plan(op,inspect=["bogus"])
bad_capability:s.ReleaseCapability=None
def bad_check(project:s.Project)->None: project.check(scope="subtree")
def old_driver(driver:s.DriverWitness)->None: print(driver["can_release"])
def bad_hop(hop:s.CycleHop)->str: return hop["to"]["bit"]
def bad_cycle(c:s.CycleWitness)->str: return c["members"][0]["instance_path"]
def bad_boundary(b:s.AnalysisBoundary)->int: return b["kind"]
def bad_gap(g:s.CoverageGap)->int: return g["component"]
p.extract_subcircuit("Missing",[{"id":1}])
p.auto_partition(1,appearance={"kind":"auto"})
infer:s.PatchOp={"op":"auto_partition","circuit":1,"appearance":{}}
badgroup:s.PatchOp={"op":"auto_partition","circuit":1,"groups":[{"name":"A","components":[{"id":1}]}]}
badchoice:s.PlanOp={"op":"auto_partition","circuit":1,"appearance":{},"eligibility":{"include":[1]}}
p.add_polyline([(0,0)],corner="auto")
p.add_raw_wire((0,0),(10,0),contacts=[])
p.connect_net([],intent="legacy")
p.connect_net([],fallback="tunnel")
p.connect_net([],tap_search="unbounded")
p.remove_component(target={"alias":"a","id":1})
p.update_component({"bits":"one"},target=1)
p.edit_pla(1,cells=[{"plane":"and","column":0,"row":0,"value":True}])
p.edit_pla(1,cells=[{"plane":"or","column":0,"row":0,"value":"direct"}])
p.write_rom(1,address=0,mode="overlay")
p.write_rom(1,address=0,mode="overlay",words=[1],hex_path="a")
p.route_nets(1,[],policy={"invalid":True})
p.route_nets(1)
badlanes:s.RouteNetsOp={"op":"route_nets","circuit":1}
p.route_nets(1,bundles=[{"axis":"x","coordinate":80,"nets":[]}])
p.route_nets(1,bundles=[{"axis":"vertical","coordinate":80,"nets":[{"style":"tunnel","endpoints":[]}]}])
p.route_nets(1,bundles=[{"axis":"horizontal","coordinate":80,"nets":[{"trunk":{"x":20},"endpoints":[]}]}])
p.route_nets(1,[],avoid_labels="renderer")
p.connect_net([],keepouts=[(1,2)])
p.layout_circuit(1,align=[{"axis":"x","edge":"left","members":[]}])
p.layout_circuit(1,distribute=[{"axis":"y","mode":"distance","spacing":40,"members":[]}])
s.RoutingPolicy(avoid_labels="exact")
s.RoutingPolicy(forbid_dangling="no")
p.route_nets(1,[],forbid_dangling=1)
p.connect_net([],forbid_dangling="reject")
s.NetSpec([],forbid_dangling=1)
def bad_stub(stub:s.StubSummary)->None: side=stub["directions"]["up"]
def bad_hug(hug:s.BoundaryHuggingWire)->None: point= hug["point"]
def bad_lanes(sheet:s.CircuitBuilder)->None: sheet.route_nets()
def bad_placement(sheet:s.CircuitBuilder)->None: sheet.layout(align=[{"axis":"x","members":[1,2]}])
def bad_spacing(sheet:s.CircuitBuilder)->None: sheet.layout(distribute=[{"axis":"x","members":[]}])
p.disconnect_net(1)
p.synthesize_circuit(name="X",inputs=["A"],outputs=["Y"])
p.synthesize_circuit(name="X",inputs=["A"],outputs=["Y"],table={"Y":"01"},expressions={"Y":"A"})
p.synthesize_circuit(name="X",inputs=["A"],outputs=["Y"],expressions={"Y":"A"},form="sop")
p.synthesize_circuit(name="X",inputs=["A"],outputs=["Y"],table={"Y":"01"},basis="nor")
p.synthesize_circuit(name="X",inputs=["A"],outputs=["Y"],table={"Y":[2,0]})
p.synthesize_circuit(owner=1,inputs=["A"],outputs=["Y"],table={"Y":"01"})
p.synthesize_circuit(owner=1,replace=False,inputs=["A"],outputs=["Y"],table={"Y":"01"})
p.synthesize_circuit(name="X",replace=True,inputs=["A"],outputs=["Y"],table={"Y":"01"})
def bad_sheet(sheet:s.CircuitBuilder)->None: sheet.synthesize(inputs=["A"],outputs=["Y"],table={"Y":"01"})
def bad_form(sheet:s.CircuitBuilder)->None: sheet.synthesize(replace=True,inputs=["A"],outputs=["Y"],expressions={"Y":"A"},form="pos")
bad_target:s.PatchOp={"op":"synthesize_circuit","circuit":1,"inputs":["A"],"outputs":["F"],"table":{"F":"10"}}
bad_cover:s.PlanOp={"op":"synthesize_circuit","name":"X","inputs":["A"],"outputs":["F"],"expressions":{"F":"A"},"form":"sop"}
bad_spec:s.SynthesizeCircuitOp={"op":"synthesize_circuit","name":"X","inputs":["A"],"outputs":["F"],"expressions":{"F":"A"},"table":{"F":"01"}}
p.disconnect_net(1,components=[{"label":"Gate"}])
p.disconnect_net(1,endpoints=[{"id":1}])
p.reroute_nets(1)
p.reroute_nets(1,moves=[{"target":{"id":2},"position":(0,0),"facing":"East"}])
p.reroute_nets(1,components=[{"id":2}],net_overrides=[{"endpoint":{"id":1,"port":0},"tap_search":"random"}])
badmove:s.RerouteMove={"target":{"alias":"g"},"facing":"east"}
badnet:s.PlanOp={"op":"disconnect_net","circuit":1,"components":[{"id":1}],"remove_tunnels":None}
badroute:s.PatchOp={"op":"reroute_nets","circuit":1,"components":[{"id":1}],"replace_tunnels":"yes"}
def wrong_sheet(sheet:s.CircuitBuilder)->None: sheet.disconnect_net(endpoints=[sheet.component(1)])
def wrong_move(sheet:s.CircuitBuilder)->None: sheet.reroute_nets(moves=[{"target":sheet.component(1)[0],"position":(0,0)}])
p.connect_ports({"port":0},{"id":2,"port":0})
p.add_plugin("tool",(0,0),properties={"bad":3})
p.update_appearance(1,bindings=[{"pin":{"id":1},"side":"east"}])
p.update_appearance(1,bindings=[],preserve_artwork=True)
p.set_appearance(1,replace_artwork="yes")
old:s.PatchOp={"op":"update_appearance","circuit":1,"bindings":[],"preserve_artwork":True}
wrong:s.PlanOp={"op":"update_appearance","id":1,"bindings":[],"materialize_default":1}
bad_symbol:s.PlanOp={"op":"set_appearance","circuit":1,"materialize_default":True}
p.move_component((0,0),id=1)
p.layout_circuit(1, lock_x=[1])
p.layout_circuit(1, single_fanout={"rotate":True})
p.layout_circuit(1, single_fanout={"mode":"nearby","distance":"20"})
s.LayoutConfig(text="top")
s.LayoutConfig(connectivity="auto")
bad:s.PlanOp={"op":"layout_circuit","circuit":1,"partial_columns":[{"index":3,"members":[1]}]}
bad2:s.PatchOp={"op":"layout_circuit","circuit":1,"wire_action":"keep"}
plan:s.PlanOp={"op":"remove_circuit","id":1}
op:s.PatchOp={"op":"typo","circuit":1}
rom:s.PatchOp={"op":"write_rom","circuit":1,"target":{"id":1},"mode":"overlay","address":0,"words":[2],"hex_path":"a"}
"#;
    fs::write(fixture.0.join("positive.py"), positive).unwrap();
    fs::write(fixture.0.join("negative.py"), negative).unwrap();
    let mut cmd = if Command::new("pyright").arg("--version").output().is_ok() {
        Command::new("pyright")
    } else {
        let mut uvx = Command::new("uvx");
        uvx.args(["--offline", "pyright"]);
        if !uvx
            .arg("--version")
            .output()
            .is_ok_and(|v| v.status.success())
        {
            eprintln!("Pyright is unavailable offline. Operation coverage passed.");
            return;
        }
        let mut uvx = Command::new("uvx");
        uvx.args(["--offline", "pyright"]);
        uvx
    };
    let result = cmd
        .current_dir(&fixture.0)
        .args([
            "--outputjson",
            "--pythonversion",
            "3.10",
            "positive.py",
            "negative.py",
        ])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&result.stdout).expect("Pyright JSON report");
    let mut rejected = std::collections::BTreeSet::new();
    for d in report["generalDiagnostics"].as_array().unwrap() {
        assert!(d["file"].as_str().unwrap().ends_with("negative.py"), "{d}");
        assert_eq!(d["severity"], "error");
        rejected.insert(d["range"]["start"]["line"].as_u64().unwrap() as usize);
    }
    assert_eq!(rejected, (2..negative.lines().count()).collect());
}

#[test]
fn relative_layout_and_bundle_builders_replay_measured_plans() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("lanes.py"),
        r#"
import slew as s
with s.managed() as ctx, ctx.client.create("lanes.lrs") as project:
    zone = [[[-50,-80],[0,-40]]]
    patch = s.PatchBuilder(policy=s.RoutingPolicy(avoid_labels="measured",keepouts=zone))
    sheet = s.CircuitBuilder(patch,1)
    a = sheet.add("Pin",(0,0),alias="a")
    b = sheet.add("Pin",(300,100),alias="b",output=True,facing="west")
    sheet.layout(pinned=[a], config=s.LayoutConfig(
        distribute=[{"axis":"x","spacing":300,"members":[a,b]}],
        align=[{"axis":"y","edge":"anchor","members":[a,b]}],keepouts=zone,
        avoid_labels="estimated"))
    zone.clear()
    layout = patch.pop_plan()
    assert len(layout["keepouts"]) == 1
    proposal = project.plan(layout,after=patch)["proposal"]
    assert proposal["placements"][1]["position"] == [300,0]
    patch.append(layout)
    sheet.route_nets(bundles=[{"axis":"horizontal","coordinate":100,"nets":[
        {"endpoints":[a[0],b[0]],"taps":[s.Tap(b[0],(300,100))]}]}],explain=True)
    op = patch.pop_plan()
    assert len(op["policy"]["keepouts"]) == 1 and "nets" not in op
    raw = s.PatchBuilder().route_nets(1,policy=op["policy"],explain=True,
        bundles=[{"axis":"horizontal","coordinate":100,"nets":[
            {"endpoints":[{"alias":"a","port":0},{"alias":"b","port":0}],
             "taps":[{"endpoint":{"alias":"b","port":0},"at":[300,100]}]}]}])
    assert raw.pop_plan() == op
    route = project.plan(op,after=patch)["proposal"]
    assert route["nets"][0]["lane_coordinate"] == 100
    assert project.patch(patch.ops+(op,))["changes"][-1] == route
    redraw = s.PatchBuilder()
    s.CircuitBuilder(redraw,1).reroute_nets(components=[s.CircuitBuilder(redraw,1).component(1)],
        avoid_labels="estimated",keepouts=[((100,-10),(200,10))])
    assert project.plan(redraw.pop_plan())["proposal"]["rerouted_nets"] == 1
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "lanes.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn w2_layout_builders_snapshot_options_and_replay_the_actual_solution() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("layout.py"),
        r#"
import slew as s
with s.managed() as ctx, ctx.client.create("placement.lrs",id_seed="w2") as p:
    before=p.snapshot()
    patch=s.PatchBuilder()
    sheet=s.CircuitBuilder(patch,1)
    note=sheet.add("Text",(100,500),props={"text":"title"})
    source=sheet.add("Constant",(0,0),facing="north")
    gate=sheet.add("NOT Gate",(300,300))
    output=sheet.add("LED",(900,350))
    offsets=[40,0]
    config=s.LayoutConfig(single_fanout={"mode":"nearby","distance":100,"offsets":offsets},
        lock_x=[gate],partial_columns=[{"index":4,"members":[gate]}])
    sheet.layout([s.NetSpec([source[0],gate[1]]),[gate[0],output[0]]],
        config=config,keep_facing=[source],lock_y=[output])
    offsets.clear()
    op=patch.pop_plan()
    assert op["single_fanout"]["offsets"]==(40,0)
    proposal=p.plan(op,after=patch)["proposal"]
    assert p.snapshot()==before
    assert proposal["wire_action"]=="reject" and proposal["connectivity"]=="explicit"
    assert proposal["ordered_columns"]==[[],[],[],[4],[3]]
    assert proposal["empty_levels"]==[0,1,2] and proposal["displaced_edges"]==[[3,4]]
    assert proposal["tie_break"]["order"]==["barycenter","component_id"]
    t,c,g,y=proposal["placements"]
    assert t["reason"]=="keep" and t["position"]==[100,500] and t["column"] is None
    assert c["reason"]=="nearby" and c["nearby_offset"]==40 and c["nearby_target"]==[3,1]
    assert c["column"] is None and c["row"] is None and c["inferred_column"]==1
    assert c["keep_facing"] and c["facing"]=="north" and not c["rotated"]
    assert g["position"][0]==300 and y["position"][1]==350
    assert g["column"]==4 and g["inferred_column"]==2
    ops=patch.ops+(op,)
    preview=p.patch(ops,dry_run=True)
    assert p.snapshot()==before
    replay=p.patch(ops)
    assert preview["changes"]==replay["changes"] and proposal==replay["changes"][-1]
    simple=s.PatchBuilder()
    simple.layout_circuit(1,[],text="flow",partial_columns=[{"index":0,"members":[{"id":1}]}])
    other=p.plan(simple.pop_plan())["proposal"]
    assert other["connectivity"]=="explicit" and other["placements"][0]["column"]==0
    for bad in ({"partial_columns":[{"index":True,"members":[{"id":1}]}]},
                {"single_fanout":{"mode":"nearby","offsets":[False]}}):
        try: simple.layout_circuit(1,**bad)
        except TypeError: pass
        else: raise AssertionError(bad)
    try: s.CircuitBuilder(simple,1).layout(config=config)
    except ValueError: pass
    else: raise AssertionError("accepted handles from another patch")
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "layout.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn w3_checked_edits_and_direct_protocol_match_both_builder_layers() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("strict.py"),r#"
import slew as s
with s.managed() as ctx, ctx.client.create("strict.lrs",id_seed="w3") as p:
    with p.edit() as edit:
        c=edit.circuit(1)
        c.add("Pin",(0,0))
        c.add("Pin",(200,0),output=True,facing="west")
    before=p.snapshot()
    a,b={"id":1,"port":0},{"id":2,"port":0}
    policy={"tunnel_policy":"explicit","preset":"balanced","congestion_passes":4}
    raw={"op":"connect_ports","circuit":1,"from":a,"to":b,"policy":policy,"style":"tunnel","name":"Bus","explain":True}
    low=s.PatchBuilder().connect_ports(a,b,policy=policy,style="tunnel",name="Bus",explain=True)
    high=s.PatchBuilder(policy=s.RoutingPolicy(tunnel_policy="explicit"))
    c=s.CircuitBuilder(high,1)
    c.connect(c.component(1)[0],c.component(2)[0],style="tunnel",name="Bus",explain=True)
    assert (raw,)==low.ops==high.ops
    assert p.patch([raw],dry_run=True)["changes"]==p.patch(low,dry_run=True)["changes"]==p.patch(high,dry_run=True)["changes"]
    with p.edit(dry_run=True) as edit:
        c=edit.circuit(1)
        c.add_raw_wire((100,-100),(100,100))
        line=c.add_polyline([(0,0),(200,0)],contacts=[s.Tap(c.component(1)[0],(0,0)),
             s.WireTap(c.wire(id=3),(100,0)),s.Tap(c.component(2)[0],(200,0))])
        one=c.add_raw_polyline([(0,200),(100,300)],corner="hv")
        many=c.add_raw_polyline([(0,400),(100,500)],corner="vh",split=True)
    change,=edit.changes_for(line)
    assert change["op"]=="add_polyline" and len(change["wire_ids"])==2
    assert [op["op"] for op in edit.changes_for(one)]==["add_raw_polyline"]
    assert [op["op"] for op in edit.changes_for(many)]==["add_raw_wire"]*2
    try:
        with p.edit() as edit:
            c=edit.circuit(1)
            c.add_wire((0,0),(200,0))
    except s.CliError as e:
        d=e.route_details()
        assert d["field_path"]=="from" and d["reason"]=="foreign_contact"
    else:
        raise AssertionError("unauthorized join")
    try:
        with p.edit() as edit:
            c=edit.circuit(1)
            g=c.add("NOT Gate",(300,200))
            c.extract("Box",[g],appearance={"kind":"default"},position=(0,0))
    except s.CliError as e:
        d=e.placement_details()
        assert e.code=="placement_blocked" and d["candidate_count"]==1 and d["windows"]==[]
        assert e.route_details() is None
    else:
        raise AssertionError("occupied placement")
    assert p.snapshot()==before
"#).unwrap();
    let result = fixture.run(&["run", "strict.py"]);
    assert_eq!(result["ok"], true, "{result}");
}

#[test]
fn reusable_guides_and_disconnect_groups_round_trip_through_both_builders() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("guides.py"),r#"
import slew as s
with s.managed() as ctx, ctx.client.create("guides.lrs") as project:
    guide = s.RouteGuide(trunk=s.via_x(80))
    with project.edit() as edit:
        sheet=edit.circuit(1)
        a=sheet.add("Pin",(0,0),label="A")
        b=sheet.add("Pin",(200,100),output=True,facing="west",label="B")
        sheet.add("Pin",(0,300),label="C")
        sheet.add("Pin",(0,300),output=True,facing="west",label="D")
        sheet.route_nets([s.NetSpec([a[0],b[0]],guide=guide)])
        assert edit.patch.ops[-1]["nets"][0]["trunk"]=={"x":80}
    endpoint={"id":1,"port":0}
    for option, expected in [
        ({"trunk":s.via_x(100)},{"x":100}), ({"trunk":s.via_y(40)},{"y":40}),
        ({"guide":guide},{"x":80}), ({"guide":s.via_y(60)},{"y":60}),
        ({"trunk":{"x":90}},{"x":90}),
    ]:
        with project.edit() as edit:
            sheet=edit.circuit(1)
            port=sheet.component(1)[0]
            sheet.reroute_nets(endpoints=[port],net_overrides=[s.SheetNetOverride(endpoint=port,**option)])
            raw={"endpoint":endpoint,"trunk":expected}
            low=s.PatchBuilder().reroute_nets(1,endpoints=[endpoint],net_overrides=[raw])
            assert edit.patch.ops==low.ops
        assert edit.result["changes"][0]["rerouted_nets"]==1
    change=project.patch(s.PatchBuilder().disconnect_net(1,components=[{"id":1},{"id":3}]))["changes"][0]
    groups=s.affected_net_endpoints(change)
    assert len(groups)==2
    route=next(g for g in groups if not g["retained_abutments"])
    other=next(g for g in groups if g["retained_abutments"])
    assert other["retained_abutments"]==change["retained_abutments"]
    assert other["retained_abutments"][0]["position"]==[0,300]
    route["endpoints"].reverse()
    assert route["endpoints"]!=change["affected_nets"][groups.index(route)]["endpoints"]
    project.patch(s.PatchBuilder().connect_net(route["endpoints"],trunk={"x":80}))
    assert project.check()["ok"]
    assert not project.metrics()["totals"]["dangling_wire_ends"]
"#).unwrap();
    let result = fixture.run(&["run", "guides.py"]);
    assert_eq!(result["ok"], true, "{result}");
}

#[test]
fn b3_shell_and_sdk_use_the_same_live_ram_view() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("bank.lrs"),
        super::memory_project::memory_project(),
    )
    .unwrap();
    let args = [
        "render",
        "bank.lrs",
        "--circuit",
        "Bank",
        "--output",
        "bank.png",
        "--memory-views",
        r#"[{"target":{"id":1},"address":5}]"#,
    ];
    assert_eq!(fixture.run(&args)["error"]["code"], "invalid_arguments");
    let image = fixture.run(&[&args[..], &["--simulate"]].concat());
    assert_eq!(image["ok"], true, "{image}");
    fs::write(
        fixture.0.join("bank.py"),
        r#"
import slew as s
with s.managed() as ctx, ctx.client.open("bank.lrs") as project:
    project.simulation.open("Bank")
    plain = project.render("plain.png")
    frame = project.render("sdk.png", memory_views=[{"target":{"id":1},"address":5}])
    assert plain["sha256"] != frame["sha256"]
    print(frame["sha256"])
"#,
    )
    .unwrap();
    let result = fixture.run(&["run", "bank.py"]);
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        result["data"]["stdout"].as_str().unwrap().trim(),
        image["data"]["sha256"]
    );
}

#[cfg(unix)]
#[test]
fn b3_one_shot_exports_share_the_stable_sibling_lock_across_processes() {
    use slew_preferences::storage::lock_target;
    use std::os::unix::fs::MetadataExt;
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("bank.lrs"),
        super::memory_project::memory_project(),
    )
    .unwrap();
    for args in [
        ["python", "sdk", "--output", "slew.py"],
        ["render", "bank.lrs", "--output", "bank.png"],
    ] {
        let target = fixture.0.join(args[3]);
        let sidecar = fixture.0.join(format!("{}.lock", args[3]));
        let lock = lock_target(&target).unwrap();
        let inode = fs::metadata(&sidecar).unwrap().ino();
        assert_eq!(fixture.run(&args)["error"]["code"], "conflict");
        assert!(!target.exists());
        drop(lock);
        assert_eq!(fixture.run(&args)["ok"], true);
        assert_eq!(fs::metadata(&sidecar).unwrap().ino(), inode);
        fs::write(&target, b"existing").unwrap();
        let forced = [&args[..], &["--force"]].concat();
        let lock = lock_target(&target).unwrap();
        assert_eq!(fixture.run(&forced)["ok"], false);
        assert_eq!(fs::read(&target).unwrap(), b"existing");
        drop(lock);
        assert_eq!(fixture.run(&forced)["ok"], true);
        assert_ne!(fs::read(&target).unwrap(), b"existing");
        let metadata = fs::metadata(&sidecar).unwrap();
        assert_eq!(metadata.len(), 0);
        assert_eq!(metadata.ino(), inode);
    }
}

#[test]
fn c1_sdk_set_input_kind_narrows_live_and_isolated_selectors() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("targets.py"),
        r#"
import slew as s

with s.managed() as ctx, ctx.client.create("targets.lrs") as project:
    project.patch(s.PatchBuilder()
        .add_component("Pin", (0, 0), properties={"label": "Data"})
        .add_component("Tunnel", (100, 0), properties={"label": "Data"}))
    sim = project.simulation
    sim.open(capture={"abnormal_changes": True, "mode": "full_scan"})
    sim.set_input(1, label="Data", kind="Pin")
    pin = {"label": "Data", "kind": "Pin"}
    assert sim.state([pin])["watch"][0]["number"] == 1
    assert sim.state()["capture"]["mode"] == "full_scan"
    assert sim.explain(pin, detail="summary", expand_budget=True)["budget_attempts"] == 1
    options: s.OnFailure = {"expand_budget": True, "detail": "summary"}
    failed = sim.test([s.step.assert_signal(pin,"eq",1)], explain_on_failure=options)
    assert failed["failure"]["explanation"]["budget_attempts"] == 1
    steps = [s.step.set_input("Data", 1, kind="Pin"), s.step.assert_signal(pin, "eq", 1)]
    assert sim.batch([{"steps": steps}])["cases"][0]["passed"]
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "targets.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn c4_authoring_checks_colors_slices_and_single_driver_tunnels() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("author.py"),
        r#"
import slew as s

def rejected(f, *args, **kw):
    try:
        f(*args, **kw)
    except ValueError:
        return
    raise AssertionError((f, args, kw))

assert s.color_rgb([1, 2, 255, 0]) == (1, 2, 255)
assert s.color_rgba((1, 2, 3), 0) == (1, 2, 3, 0)
assert s.color_rgba([1, 2, 3, 4], 5) == (1, 2, 3, 4)
for bad in ([], [1, 2], [1, 2, 3, 4, 5], (0, -1, 0), (0, True, 1), (0, 0, 0, 256), (1.0, 2, 3)):
    rejected(s.color_rgb, bad)
    rejected(s.color_rgba, bad)
rejected(s.color_rgba, (1, 2, 3), False)
assert s.snap_point((-5, 15)) == (-10, 20)
assert s.snap_point([2, -2], 3) == (3, -3)
assert s.snap_point((4.99, -4.99)) == (0, 0)
for bad in (0, -1, 3.5, True):
    rejected(s.snap_coord, 1, bad)
for bad in (float("inf"), float("nan"), True):
    rejected(s.snap_coord, bad)

patch = s.PatchBuilder()
for part in [(-1, 2), (0, 0), (1, 32), (True, 1), (0, 1, "")]:
    rejected(s.BusSlice, *part)
for width, parts in [
    (33, [(0, 2)]), (0, []), (True, [(0, 1)]), (8, []), (8, [(6, 3)]),
    (8, [(0, 4, "field")]), (8, [(0, 4), (3, 2)]), (8, [s.BusSlice(0, 1, "A"), s.BusSlice(1, 2, "A")]),
]:
    rejected(patch.split_bus, (0, 0), width=width, slices=parts)
rejected(patch.add_text, (0, 0), "invalid", color=[0, 0, 256])
assert not patch.ops
bus = patch.split_bus((100, 0), width=32, slices=[s.BusSlice(24, 8, "hi"), (0, 4)])
assert bus.branches["hi"] == bus.branches[0]
assert patch.ops[0]["properties"]["mapping"] == (1,)*4 + (None,)*20 + (0,)*8
packed = patch.pack_bus((400, 0), width=32, slices=[(31-i, 1) for i in range(32)])
assert patch.ops[-1]["properties"]["mapping"] == tuple(reversed(range(32)))
assert bus.component.selector != packed.component.selector

with s.managed() as ctx, ctx.client.create("author.lrs") as project:
    with project.edit() as batch:
        p = batch.patch
        p.add_text((0, 200), "RGB", color=(12, 34, 56))
        sheet = batch.circuit(1)
        note = sheet.add("Text", (0, 260), props={"text":"RGBA", "color":[9,8,7]})
        sheet.update(note, {"color": (1, 2, 3, 0)})
        wr = sheet.add("Pin", (0, 0), bits=8, label="Enable")
        a = sheet.add("Pin", (400, 0), bits=8, label="A", output=True, facing="west")
        b = sheet.add("Pin", (400, 100), bits=8, label="B", output=True, facing="west")
        nets = p.net_domain()
        for name in ("", " Wr", "A\nB", "x"*65):
            rejected(nets.register, name, 8, wr[0])
        rejected(nets.register, "Wr", 33, wr[0])
        rejected(nets.register, "Wr", 8, wr[0], sinks=[bus.combined])
        nets.register("Wr", 8, wr[0])
        before = p.ops
        rejected(nets.emit)
        rejected(p.net_domain(1).register, "Wr", 8, a[0])
        rejected(s.NetDomain(p).register, "Wr", 4, b[0])
        rejected(nets.sink, "Other", a[0])
        rejected(nets.sink, "Wr", a[0], width=4)
        rejected(nets.sink, "Wr", bus.combined)
        rejected(nets.sink, "Wr", wr[0])
        assert p.ops == before and not p.net_domain("other").summary()
        nets.sink("Wr", a[0], width=8)
        nets.sink("Wr", {"alias": b.selector, "port": 0})
        nets.emit()
        nets.emit()
        assert nets.summary() == {"Wr": {"width": 8, "fanout": 2, "tunnels": 3}}
        rejected(nets.sink, "Wr", a[0])
        rejected(nets.register, "Wr", 8, wr[0])
        assert len(p.ops) == len(before)+1 and p.ops[-1]["op"] == "route_nets"
    components = project.snapshot()["circuits"][0]["components"]
    assert [c["color"] for c in components if c["kind"] == "Text"] == [[12,34,56,255], [1,2,3,0]]
    tunnels = [c for c in components if c["kind"] == "Tunnel"]
    assert [(c["label"], c["bits"]) for c in tunnels] == [("Wr", 8)] * 3
    sim = project.simulation
    sim.open()
    sim.set_input(0xA5, label="Enable")
    assert [v["number"] for v in sim.state(["A", "B"])["watch"]] == [0xA5, 0xA5]
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "author.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn c4_instance_ram_lanes_and_keyboard_events_run_live_and_in_batches() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("io.wasm"), slew_plugin_fixtures::text_io()).unwrap();
    fs::write(
        fixture.0.join("lanes.py"),
        r#"
import slew as s

def rejected(f, *args, **kw):
    try:
        f(*args, **kw)
    except ValueError:
        return
    raise AssertionError((f, args, kw))

import json

labels = ["B0", "B1", "B2", "B3"]
for lanes in [[], labels[:3], labels + ["B4"], [1, 2, 3, 1], [1, 2, True, 4],
              [1, 2, 3, {"port":0}], [1, 2, 3, {"id":4,"label":"B3"}]]:
    rejected(s.ByteLaneRam, lanes)
ram = s.ByteLaneRam(labels)
for bad in (-1, 1 << 32, True, 3.0):
    rejected(ram.assert_u32_steps, bad, 1)
    rejected(ram.assert_u32_steps, 0, bad)
    rejected(ram.write_u32_words, [1, bad])
assert ram.write_u32_words([]) == ([], [], [], [])
words = [0, 0x80FE2301, 0xFFFFFFFF]
data = ram.write_u32_words(words)
assert data == ([0, 1, 255], [0, 0x23, 255], [0, 0xFE, 255], [0, 0x80, 255])
for bad in ("", "x\0y", "x"*257, "é"*129):
    rejected(s.keyboard_text, bad)
assert json.loads(s.keyboard_text("é"*128)) == {"type":"text","text":"é"*128}
assert s.keyboard_text('A\n"') == r'{"type":"text","text":"A\n\""}'
assert s.keyboard_special("ArrowLeft") == '{"type":"special","key":"ArrowLeft"}'
assert s.keyboard_ctrl("C") == '{"type":"ctrl","key":"C"}'
for bad in ("c", "Enter", "AB", "é"):
    rejected(s.keyboard_ctrl, bad)
rejected(s.keyboard_special, "Return")

with s.managed() as ctx, ctx.client.create("lanes.lrs") as p:
    with p.edit() as batch:
        sheet = batch.circuit(1)
        bank = batch.add_circuit("Bank")
        lanes = [bank.add("RAM", (200*i, 0), bits=8, label=k) for i,k in enumerate(labels)]
        bank.add("RAM", (800, 0), bits=16, label="Wide")
        sheet.add_subcircuit(bank, (0, 0), label="First")
        sheet.add_subcircuit(bank, (0, 200), label="Second")
        source = {"plugin":"org.slew.lumen-io","version":"1.0.0","path":"io.wasm"}
        keys = sheet.add_plugin(source, "ext_keyboard", (500, 0))
        sheet.connect(sheet.add("Constant", (300, 70), value=1)[0], keys["en"])
        sheet.connect(sheet.add("Constant", (300, 90), value=0)[0], keys["addr"])
    key_id = batch.final(keys)["id"]
    path = ["Second"]
    high = {"agent_id":batch.final(lanes[3])["agent_id"]}
    ram = s.ByteLaneRam(["B0", batch.final(lanes[1])["id"], {"label":"B2"}, high], path=path)
    path.clear()
    high.clear()
    sim = p.simulation
    sim.open()
    steps = []
    for label, values in zip(labels, data):
        sim.memory_write(values, label=label, path=["Second"], address=8)
        steps.append(s.step.memory_write({"label":label, "path":["Second"]}, words=values, address=8))
    for i, value in enumerate(words):
        assert ram.read_u32(sim, 8+i) == value
        checks = ram.assert_u32_steps(8+i, value)
        assert len(checks) == 4
        steps.extend(checks)
    assert s.ByteLaneRam(labels, path=["First"]).read_u32(sim, 9) == 0
    bad = s.ByteLaneRam(["Wide", 1, 2, 3], path=["First"])
    rejected(bad.read_u32, sim, 8)
    target = {"id": key_id, "port": "rdata"}
    for arg, byte in [(s.keyboard_text("A"), 65), (s.keyboard_special("ArrowLeft"), 0x82),
                      (s.keyboard_ctrl("C"), 3)]:
        sim.plugin_action("clear", id=key_id)
        sim.plugin_action("input", arg, id=key_id)
        assert sim.state([target])["watch"][0]["number"] == byte
        steps += [s.step.plugin_action(key_id, "clear"), s.step.plugin_action(key_id, "input", arg),
                  s.step.assert_signal(target, "eq", byte)]
    case = sim.batch([{"steps":steps}])["cases"][0]
    assert case["passed"], case
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "lanes.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn c4_dependencies_validate_project_paths_tools_and_missing_modules() {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("input.wasm"),
        slew_plugin_fixtures::keyboard(),
    )
    .unwrap();
    fs::write(
        fixture.0.join("lumen-io.wasm"),
        slew_plugin_fixtures::text_io(),
    )
    .unwrap();
    fs::write(
        fixture.0.join("inventory.py"),
        r#"
import slew as s

with s.managed() as ctx, ctx.client.create("inventory.lrs") as p:
    assert p.dependencies() == []
    with p.edit() as batch:
        source = {"plugin":"org.slew.lumen-io","version":"1.0.0","path":"lumen-io.wasm"}
        top = batch.circuit(1)
        top.add_plugin(source, "ext_keyboard", (0, 0))
        bank = batch.add_circuit("Bank")
        bank.add_plugin(source, "ext_keyboard", (0, 0))
        bank.add_plugin(source, "ext_buzzer", (500, 0))
        keys = top.add_plugin({"plugin":"org.slew.input","version":"1.0.0","path":"input.wasm"},
                              "keyboard", (500, 0))
        top.remove(keys)
    before = p.snapshot()
    assert "dependencies" not in before
    deps = p.dependencies()
    assert deps == p.snapshot(1, fields=["dependencies"])["dependencies"]
    assert [d["id"] for d in deps] == ["org.slew.input", "org.slew.lumen-io"]
    assert [d["tools"] for d in deps] == [[], ["ext_buzzer", "ext_keyboard"]]
    for d in deps:
        assert d["version"] == "1.0.0" and d["status"] == "loaded"
        assert d["path"] == str(ctx.root / (d["id"].split(".")[-1]+".wasm"))
    assert p.snapshot() == before
    p.save()
    sim = p.simulation
    sim.open()
    live = sim.state()
    assert p.dependencies() == deps and sim.state() == live
    # Remove one module and replace the other with a valid module of the wrong identity.
    (ctx.root / "input.wasm").replace(ctx.root / "lumen-io.wasm")
    missing = p.dependencies()
    assert [d["tools"] for d in missing] == [d["tools"] for d in deps]
    for dep in missing:
        assert dep["status"] == "missing" and dep["error"]
        assert dep["path"].endswith(".wasm")
    assert sim.state() == live
"#,
    )
    .unwrap();
    let reply = fixture.run(&["run", "inventory.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn managed_libraries_and_both_bundle_transports_reopen_without_originals() {
    let fixture = Fixture::new();
    let root = &fixture.0;
    let source = root.join("source");
    fs::create_dir(&source).unwrap();
    fs::write(root.join("prefs.json"), r#"{"version":22}"#).unwrap();
    fs::write(source.join("input.wasm"), slew_plugin_fixtures::keyboard()).unwrap();
    let run = |args: &[&str]| {
        let mut cmd = vec!["--library-config", "prefs.json"];
        cmd.extend_from_slice(args);
        let mut reply = fixture.run(&cmd);
        assert_eq!(reply["ok"], true, "{args:?} {reply}");
        reply["data"].take()
    };
    let script = |code: &str| {
        fs::write(root.join("libraries.py"), code).unwrap();
        run(&["run", "libraries.py"]);
    };
    script(
        r#"
import slew as s
with s.managed() as ctx, ctx.client.create("source/Controls.lrs",main="Pad") as p:
    p.simulation.open()
    trial = p.add_library("source/input.wasm",dry_run=True)
    assert trial["revision"] == 0 and not p.dependencies()
    p.simulation.state()
    plugin = p.add_library("source/input.wasm",guard={"revision":0})
    assert plugin["revision"] == 1 and plugin["registered_plugins"] == trial["registered_plugins"]
    try: p.simulation.state()
    except s.CliError as e: assert e.code == "simulation_not_open"
    else: raise AssertionError("stale runtime")
    with p.edit() as edit:
        keys = edit.add_circuit("Keys")
        keys.set_visibility("private")
        device = keys.add_plugin(plugin["registered_plugins"][0], "keyboard", (100,100))
        held = keys.add("Pin",(460,100),bits=8,output=True,facing="west",label="Held")
        keys.connect(device["held"],held[0])
        pad = edit.circuit(1)
        instance = pad.add_subcircuit(keys,(100,100))
        out = pad.add("Pin",(400,100),bits=8,output=True,facing="west",label="Code")
        pad.connect(instance["Held"],out[0])
    p.save()
    assert p.library_catalog("plugin")["libraries"][0]["tier"] == "project"
"#,
    );
    for name in ["input.wasm", "Controls.lrs"] {
        let installed = run(&["library", "install", &format!("source/{name}")]);
        assert_eq!(installed["changed"], true);
    }
    fs::remove_dir_all(&source).unwrap();
    let circuits = run(&["library", "list", "--kind", "circuit"]);
    let pad = &circuits["libraries"][0];
    assert_eq!(pad["tier"], "global");
    assert_eq!(pad["circuits"].as_array().unwrap().len(), 1);
    assert_eq!(pad["circuits"][0]["name"], "Pad");
    assert_eq!(pad["plugin_sources"][0]["plugin"], "org.slew.input");
    let plugins = run(&["library", "list", "--kind", "plugin"]);
    assert_eq!(plugins["libraries"][0]["tools"][0], "keyboard");
    assert_eq!(
        plugins["libraries"][0]["sha256"].as_str().unwrap().len(),
        64
    );
    script(
        r#"
import slew as s
with s.managed() as ctx,ctx.client.create("Board.lrs",main="Main") as p:
    client = ctx.client
    pad = next(c for c in client.library_catalog("circuit")["libraries"] if c["id"]=="controls")
    assert pad["circuits"][0]["pin_count"] == 1
    dep = p.add_library("libraries/Controls.lrs",circuits=["Pad"])
    assert dep["library"]["content_sha256"] == pad["content_sha256"]
    assert len(dep["registered_plugins"]) == 1
    root, helper = dep["circuits"]
    assert not root["transitive"] and helper["transitive"]
    for block in (root, helper):
        assert dep["import_ids"][dep["library"]["id"]][block["source_circuit_agent_id"]] == block["id"]
    definition = p.snapshot(circuit=root["id"])["circuits"][0]
    upstream_pin = next(iter(definition["library_origin"]["pin_map"].values()))
    with p.edit() as edit:
        board = edit.circuit(1)
        item = board.add_subcircuit(root["id"],(100,100))
        pin = board.add("Pin",(350,100),bits=8,output=True,facing="west",label="Result")
        board.connect(item.bind_port(definition,pin=upstream_pin,direction="output",width=8),pin[0])
    p.save()
    with p.edit() as edit: edit.add_circuit("Unsaved")
    before = p.snapshot()
    result = p.export_bundle("sdk.lrsb", include_library_sources=True)
    assert result["summary"] == client.bundle_inspect("sdk.lrsb")
    assert result["summary"]["circuits"]["count"] == 4
    assert result["summary"]["project_version"] == 2
    assert result["summary"]["circuit_libraries"][0]["sha256"] == pad["content_sha256"]
    assert p.snapshot() == before and before["dirty"]
    try: p.export_bundle("sdk.lrsb")
    except s.CliError: pass
    else: raise AssertionError("bundle overwritten")
    assert p.export_bundle("sdk.lrsb", include_library_sources=True,force=True) == result
"#,
    );
    let exported = run(&[
        "bundle",
        "export",
        "Board.lrs",
        "--output",
        "cli.lrsb",
        "--include-library-sources",
    ]);
    assert_eq!(exported["summary"]["circuits"]["count"], 3);
    assert_eq!(
        exported["summary"]["wasm_modules"][0]["sha256"],
        plugins["libraries"][0]["sha256"]
    );
    assert_eq!(exported["summary"], run(&["bundle", "inspect", "cli.lrsb"]));
    script(
        r#"
import slew as s
with s.managed() as ctx,ctx.client.open("Board.lrs") as p,ctx.client.open("libraries/Controls.lrs") as up:
    snap = p.snapshot(fields=["libraries","dependencies"])
    pad = next(c for c in snap["circuits"] if c["name"]=="Controls::Pad")
    assert pad["library_origin"]["library_id"]=="controls"
    assert snap["dependencies"][0]["status"]=="loaded"
    assert all(d["status"]=="synced" for d in p.check_library_updates()["libraries"])
    p.simulation.open()
    assert p.simulation.state(["Result"])["watch"][0]["number"]==0
    try: p.patch(s.PatchBuilder(pad["id"]).set_label("Changed"))
    except s.CliError as e: assert "read-only" in str(e)
    else: raise AssertionError("edited a snapshot")
    upstream = up.snapshot("Pad")["circuits"][0]
    pin = next(c for c in upstream["components"] if c["kind"]=="Pin")
    up.patch(s.PatchBuilder(upstream["id"]).set_label("Changed"))
    up.save()
    preview = p.check_library_updates("controls")["libraries"][0]["preview"]
    assert preview["status"]=="update_available" and preview["interface_compatible"]
    guard = {"source_sha256":snap["source_sha256"],"revision":snap["revision"]}
    assert p.update_library("controls",dry_run=True,guard=guard)["preview"]==preview
    p.update_library("controls",guard=guard)
    up.patch(s.PatchBuilder(upstream["id"]).remove_component(target=pin["id"]))
    up.save()
    preview = p.check_library_updates("controls")["libraries"][0]["preview"]
    changed = next(c for c in preview["circuits"] if c["circuit"]==pad["id"])
    assert changed["removed_pins"] and changed["parent_contacts"][0]["disconnects"]
    try: p.update_library("controls")
    except s.CliError as e:
        assert e.code=="breaking_library_update" and e.details["preview"]==preview
    else: raise AssertionError("breaking pull accepted")
    p.update_library("controls",allow_breaking=True)
    detached = p.detach_library(pad["agent_id"])
    assert detached["pruned_library_id"]=="controls" and len(detached["promoted_helper_ids"])==1
    p.patch(s.PatchBuilder(pad["id"]).set_label("Local"))
"#,
    );
    for name in ["input.wasm", "Controls.lrs"] {
        assert_eq!(run(&["library", "remove", name])["removed"], true);
    }
    fs::remove_file(root.join("Board.lrs")).unwrap();
    for mode in ["local", "global"] {
        let imported = run(&[
            "bundle",
            "import",
            "cli.lrsb",
            "--output",
            &format!("cli-{mode}"),
            "--dependencies",
            mode,
        ]);
        assert_eq!(imported["mode"], mode);
        assert_eq!(imported["wasm_modules"][0]["status"], "written");
    }
    script(
        r#"
import json
import slew as s
with s.managed() as ctx:
    client = ctx.client
    for mode in ("local","global"):
        result = client.import_bundle("sdk.lrsb", "sdk-"+mode, mode=mode,
            project_name="Copy.lrs",store_dir="libraries" if mode=="global" else None)
        assert result["wasm_modules"][0]["status"]==("reused" if mode=="global" else "written")
        for sdk,path in [(True,result["project_path"]),(False,"cli-"+mode+"/Board.lrs")]:
            with client.open(path) as p:
                sheets = {c["name"]:c for c in p.snapshot()["circuits"]}
                assert ("Unsaved" in sheets)==sdk
                deps = p.check_library_updates()["libraries"]
                assert len(deps)==2 and all(d["status"]=="synced" for d in deps),deps
                assert all(d["tier"]==("project" if mode=="local" else "global") for d in deps),deps
                sim = p.simulation
                sim.open()
                assert sim.state(["Result"])["watch"][0]["number"]==0
                keys = sheets["Controls::Keys"]
                keyboard = next(c for c in keys["components"] if "plugin" in c)
                sim.open(keys["id"])
                for pressed,expected in [(True,4),(False,0)]:
                    sim.plugin_action("key",json.dumps({"type":"key","key":"ArrowLeft","pressed":pressed}),id=keyboard["id"])
                    sim.settle()
                    assert sim.state(["Held"])["watch"][0]["number"]==expected
"#,
    );
}

#[test]
fn orientation_trials_frames_sparse_groups_and_pin_bindings_share_a_guard() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("orient.py"),r#"
import itertools
import slew as s


def reject(fn, *args, **kw):
    try:
        fn(*args, **kw)
    except ValueError:
        return
    raise AssertionError((args, kw))


with s.managed() as ctx:
    with ctx.client.create("orient.lrs") as p:
        opts = dict(
            properties={"fanout": 8, "input_bits": 32},
            facing="north",
            peers=[{"port": i, "target": [-10 * i, -100]} for i in range(1, 9)],
        )
        variants = p.geometry_variants("Splitter", **opts)
        assert variants == ctx.client.geometry_variants("Splitter", **opts)
        current = variants["variants"][0]
        assert current["current"] and current["peer_distance"] == 640
        assert len(current["captions"]) == 16 and current["ordering_inversions"] == 0
        assert current["ports"][8]["source_bits"] == [28, 29, 30, 31]
        with p.edit() as edit:
            main = edit.circuit(1)
            data = main.add("Pin", (0, 200), bits=32, label="Input")
            split = main.split_bus(
                (240, 200), width=32, slices=[(4 * i, 4) for i in range(8)], facing="north"
            )
            nets = main.net_domain()
            key = "diagnostic path / " * 6
            nets.register(key, 32, data[0], style="wire")
            reject(nets.sink, key, split.combined, width=8)
            nets.sink(key, split.combined, width=32)
            nets.emit()
            assert "name" not in edit.patch.ops[-1]["nets"][0] and not nets.summary()[key]["tunnels"]
            frame = main.frame_around(
                p, [data, split.component], label="Hex row • 32 bits", padding=11, font={"size": 18}
            )
            child = edit.add_circuit("IR")
            for i in range(3):
                child.add("Pin", (100 * i, 0), label="IR" if i else "", bits=i + 1, output=bool(i))
        split_id = edit.final(split.component)["id"]
        frame_box = edit.final(frame)["bounds"]
        assert all(v % 10 == 0 for pnt in frame_box for v in pnt)
        layout = p.metrics(circuit=1, labels="measured", text_scope="static")["circuits"][0]["layout"]
        for item in layout["labels"]["items"]:
            box = item["bounds"]
            if item["object_kind"] == "frame_badge":
                assert box[1][1] < frame_box[0][1] and box[1][0] <= frame_box[1][0]
            else:
                assert all(
                    frame_box[0][j] + 11 <= box[0][j] <= box[1][j] <= frame_box[1][j] - 11
                    for j in (0, 1)
                )
        sim = p.simulation
        sim.open()
        sim.set_input(0x76543210, label="Input")
        watch = [{"id": split_id, "port": i} for i in range(1, 9)]
        assert [v["number"] for v in sim.state(watch=watch)["watch"]] == list(range(8))
        snapshot = p.snapshot()
        child = snapshot["circuits"][1]
        with p.edit(dry_run=True) as trial:
            sheet = trial.circuit(1)
            instance = sheet.add_subcircuit(child["id"], (500, 300))
            for i, pin in enumerate(child["interface_ports"]):
                kw = dict(direction="output" if pin["output"] else "input", width=pin["bits"])
                stable = next(
                    v["agent_id"] for v in child["appearance"]["ports"] if v["pin"] == pin["pin"]
                )
                assert instance.bind_port(child, pin=stable, **kw) == instance[i]
                assert instance.bind_port(child, index=i, **kw) == instance.bind_port(
                    child, pin=pin["pin"], **kw
                )
                reject(instance.bind_port, child, index=i, width=32, direction=kw["direction"])
                reject(
                    instance.bind_port,
                    child,
                    index=i,
                    width=pin["bits"],
                    direction="input" if pin["output"] else "output",
                )
            reject(instance.bind_port, child, pin="IR", direction="output", width=2)
            groups = [
                s.BusGroup([(0, 2), (6, 2)], "outer"),
                s.BusGroup([(2, 1)], discard=True),
                s.BusGroup([(3, 3)], "mid"),
            ]
            bus = sheet.gather_bus(
                (500, 500), width=8, groups=groups, appearance="right", bit_order="descending"
            )
            assert bus.branches["outer"] == bus.branches[1]
            reject(sheet.pack_bus, (0, 0), width=8, slices=[*groups, (2, 1)])
            wire = snapshot["circuits"][0]["wires"][0]
            sheet.frame_around(p, [sheet.component(split_id)], wires=[sheet.wire(id=wire["id"])])
        assert trial.final(bus.component)["ports"][2]["source_bits"] == [0, 1, 6, 7]
        assert trial.final(bus.component)["ports"][1]["source_bits"] == [3, 4, 5]
        rotate = s.PatchBuilder()
        rotate.reroute_nets(
            1,
            moves=[
                {
                    "target": {"id": split_id},
                    "position": [240, 200],
                    "appearance": "center",
                    "facing": "south",
                }
            ],
        )
        bad = dict(
            op="update_component",
            circuit=1,
            id=split_id,
            properties={"mapping": [0], "bit_order": "descending"},
        )
        compare = p.compare_plans(
            [("baseline", None), ("rotate", rotate), ("bad", bad)], metrics_options={"circuit": 1}
        )
        by_name = {trial["name"]: trial for trial in compare["ranked"]}
        assert by_name["bad"]["failure"]["code"] == "invalid_property"
        assert by_name["rotate"]["check"]["ok"]
        for field in (
            "bends",
            "forward_backtracks",
            "total_wire_length",
            "document_label_overlaps",
            "wire_label_collisions",
        ):
            assert field in by_name["rotate"]["delta"]
        assert p.snapshot() == snapshot
        assert [v["number"] for v in sim.state(watch=watch)["watch"]] == list(range(8))
        try:
            p.compare_plans([], guard={"revision": 0})
        except s.CliError as e:
            assert e.code == "conflict"
        else:
            raise AssertionError("stale baseline")
        replay = p.patch(
            by_name["rotate"]["operations"],
            guard=compare["guard"],
            dry_run=True,
            inspect=["check", "metrics"],
            metrics_options=dict(circuit=1, quality=True, labels="measured", text_scope="static"),
        )
        assert replay["metrics"]["totals"] == by_name["rotate"]["totals"]

    with ctx.client.create("mux.lrs") as p:
        with p.edit() as e:
            main = e.circuit(1)
            a = main.add("Pin", (0, 80), label="A")
            b = main.add("Pin", (0, 220), label="B")
            sel = main.add("Pin", (200, 350), label="S", facing="north")
            m = main.add("Multiplexer", (230, 150))
            out = main.add("Pin", (450, 150), label="Y", facing="west", output=True)
            main.route_nets([[a[0], m[2]], [b[0], m[3]], [sel[0], m[1]], [m[0], out[0]]])
        mid = e.final(m)["id"]
        for f, tr in itertools.product(["east", "north", "west", "south"], [False, True]):
            r = p.patch(
                [
                    {
                        "op": "reroute_nets",
                        "circuit": 1,
                        "moves": [
                            {
                                "target": {"id": mid},
                                "position": [230, 150],
                                "facing": f,
                                "top_right": tr,
                            }
                        ],
                    }
                ],
                inspect=["check"],
            )
            assert r["check"]["ok"]
            sim = p.simulation
            sim.open()
            for aa, bb, ss in itertools.product(range(2), repeat=3):
                sim.set_input(aa, label="A")
                sim.set_input(bb, label="B")
                sim.set_input(ss, label="S")
                y = sim.state(watch=["Y"])["watch"][0]["number"]
                assert y == [aa, bb][ss], (f, tr, aa, bb, ss, y)
"#).unwrap();
    let result = fixture.run(&["run", "orient.py"]);
    assert_eq!(result["ok"], true, "{result}");
}

#[test]
fn native_devices_run_in_managed_and_standalone_clients() {
    let fixture = Fixture::new();
    let script = r##"
import sys
import slew as s

def check(client, path):
    with client.create(path) as project:
        p=s.PatchBuilder()
        p.add_reset_pulse((0,0),ticks=2,label="Boot")
        p.add_breakpoint((0,0),active_high=False,label="End",message="ready")
        p.add_bit_slice((0,100),input_bits=16,bits=4,lsb=8)
        p.add_reduction_gate((40,100),bits=4,op="xor")
        p.add_led_bar((0,200),bits=8,bit_order="lsb_first",on_color=(0,255,0,255))
        p.add_hex_display((0,300),digits=4)
        p.add_callout((0,400),dx=-50,dy=30,elbow="hv",arrow="none",color="#102030")
        project.patch(p)
        with project.edit() as batch:
            c=batch.circuit(1)
            c.add_reset_pulse((500,0),ticks=10,active_high=False)
            c.add_breakpoint((500,0),mode="assert_equal",bits=8,enabled=False)
            c.add_bit_slice((500,100),bits=8,lsb=16)
            c.add_reduction_gate((540,100),op="and")
            c.add_led_bar((500,200),bits=32,active_high=False)
            c.add_hex_display((500,300),digits=2,show_dp=True)
            c.add_callout((500,400),elbow="vh",arrow="both",label="Observe")
            c.add("Hex Display",(500,500),properties={"digits":8,"show_dp":False})
            for props in ({"digits":9},{"show_dp":1},{"digits":True}):
                try:
                    c.add("Hex Display",(0,0),properties=props)
                except ValueError:
                    pass
                else:
                    raise AssertionError(props)
        parts=project.snapshot()["circuits"][0]["components"]
        assert len(parts)==15 and parts[5]["show_dp"] is False
        assert parts[6]["color"]==[16,32,48,255] and parts[12]["show_dp"]
        assert parts[-1]["ports"][0]["bits"]==32 and len(parts[-1]["ports"])==1
        project.save()
    with client.open(path) as project:
        sim=project.simulation
        assert sim.open()["reset_pulse_remaining"]["1"]==2
        first=sim.run(8)
        assert first["stop_reason"]=="breakpoint" and first["fault"] is None
        assert first["ticks_advanced"]==2 and first["breakpoint_hits"][0]["message"]=="ready"
        assert sim.step()["breakpoint_hits"]==sim.tick()["breakpoint_hits"]==[]
        assert sim.state()["active_breakpoints"]==[2]
        assert sim.trigger_reset_pulse("Boot")["state"]["reset_pulse_remaining"]["1"]==2
        assert sim.run(4)["breakpoint_hits"][0]["hit_count"]==2
        assert sim.reset()["state"]["reset_pulse_remaining"]["1"]==2
        assert sim.run(3,stop_on_breakpoint=False)["stop_reason"]=="tick_limit"
        assert sim.test([s.step.tick(3),s.step.trigger_reset_pulse("Boot"),s.step.tick()])["passed"]

if len(sys.argv)>1:
    with s.Client(binary=sys.argv[1]) as client:
        check(client,"standalone.lrs")
else:
    with s.managed() as ctx:
        check(ctx.client,"managed.lrs")
"##;
    fs::write(fixture.0.join("native.py"), script).unwrap();
    let reply = fixture.run(&["run", "native.py"]);
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(
        fixture.run(&["python", "sdk", "--output", "slew.py"])["ok"],
        true
    );
    let output = Command::new(if cfg!(windows) { "python" } else { "python3" })
        .current_dir(&fixture.0)
        .args(["-E", "-B", "native.py", BIN])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for file in ["managed.lrs", "standalone.lrs"] {
        assert!(
            fs::read(fixture.0.join(file))
                .unwrap()
                .starts_with(b"LRS\0\0\x04")
        );
    }
}
