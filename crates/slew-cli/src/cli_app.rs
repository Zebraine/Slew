//! The command tree owns host options. Structured arguments are validated by
//! the same protocol types used by the Python bridge and the JSON service.
use clap::{Arg, ArgAction, ArgGroup, Command, value_parser};
use std::{ffi::OsString, path::PathBuf};

fn command(
    name: &'static str,
    about: &'static str,
    detail: &'static str,
    examples: &'static str,
) -> Command {
    Command::new(name)
        .about(about)
        .long_about(detail)
        .after_help(examples)
}

fn group(cmd: Command) -> Command {
    cmd.subcommand_required(true).arg_required_else_help(true)
}

fn option(name: &'static str, value: &'static str, help: &'static str) -> Arg {
    Arg::new(name).long(name).value_name(value).help(help)
}

fn path(name: &'static str, help: &'static str) -> Arg {
    Arg::new(name)
        .required(true)
        .value_parser(value_parser!(PathBuf))
        .help(help)
}

fn output(name: &'static str) -> Arg {
    option(
        "output",
        name,
        "Create a new file and report its path and SHA-256",
    )
    .value_parser(value_parser!(PathBuf))
}

fn flag(name: &'static str, help: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .action(ArgAction::SetTrue)
        .help(help)
}

fn circuit(name: &'static str) -> Arg {
    option(name, "SEL", "Select a circuit by numeric ID or name")
}

fn jobs() -> Arg {
    option("jobs", "N", "Maximum concurrent workers (1 to 64)")
        .value_parser(value_parser!(u32).range(1..=64))
}

pub fn app() -> Command {
    group(command(
        "slew-cli",
        "Build, inspect, simulate and render Slew projects",
        "Build, inspect, simulate and render Slew projects without a desktop.\n\
        Commands return Protocol 2 JSON. Use --json for repository commands.\n\
        SDK and stub exports print source unless given --output.\n\
        Use <command> --help for options and examples.",
        "Examples\n  \
        slew-cli inspect metrics examples/counter.lrs\n  \
        slew-cli sim run examples/counter.lrs --ticks 6 --watch '[3]'\n  \
        slew-cli run build.py -- --verify",
    ))
    .bin_name("slew-cli")
    .disable_help_subcommand(true)
    .arg(
        option(
            "root",
            "DIR",
            "Confine service file paths to this directory",
        )
        .value_parser(value_parser!(PathBuf)),
    )
    .arg(option("library-config", "FILE", "Use a trusted preferences file and its sibling libraries directory")
        .value_parser(value_parser!(PathBuf)).global(true))
    .arg(
        option(
            "wasm-cache",
            "DIR",
            "Use a private absolute Wasmtime cache directory on Linux",
        )
        .value_parser(value_parser!(PathBuf)),
    )
    .arg(
        option(
            "memory-limit-mib",
            "N",
            "Shared resident memory budget in MiB (1 to 16384)",
        )
        .value_parser(value_parser!(u32).range(1..=16384))
        .default_value("512"),
    )
    .subcommand(
        command(
            "run",
            "Run a trusted Python script with the bundled SDK",
            "Run Python 3.10+ with slew on PYTHONPATH and an authenticated local bridge.\n\
            Use slew.managed() in the script. The interpreter has your OS permissions.\n\
            Script output and exit status are captured in the JSON response.",
            "Examples\n  slew-cli run build.py --timeout 60\n  slew-cli run build.py -- --verify",
        )
        .arg(path("SCRIPT", "Python source file ending in .py"))
        .arg(
            option(
                "timeout",
                "SECONDS",
                "Stop the interpreter after 1 to 3600 seconds",
            )
            .value_parser(value_parser!(u64).range(1..=3600))
            .default_value("300"),
        )
        .arg(
            option("python", "PATH", "Python interpreter (default python3)")
                .value_parser(value_parser!(PathBuf)),
        )
        .arg(
            Arg::new("ARGS")
                .last(true)
                .num_args(1..)
                .value_parser(value_parser!(OsString))
                .help("Forward arguments after -- unchanged to the script"),
        ),
    )
    .subcommand(python())
    .subcommand(library())
    .subcommand(bundle())
    .subcommand(inspect())
    .subcommand(sim())
    .subcommand(render())
    .subcommand(
        command(
            "convert",
            "Convert project formats or migrate a legacy JSON project",
            "Write a copy in the format selected by the output extension (.lrs or .circ).\n\
            Use --migrate-legacy for a JSON .lrs source and a new binary .lrs destination.",
            "Examples\n  \
            slew-cli convert old.circ --output project.lrs\n  \
            slew-cli convert --migrate-legacy old.lrs --output new.lrs",
        )
        .arg(path("INPUT", "Source project"))
        .arg(
            option("output", "OUTPUT", "Destination project")
                .required(true)
                .value_parser(value_parser!(PathBuf)),
        )
        .arg(
            flag("migrate-legacy", "Migrate a legacy JSON .lrs file")
                .conflicts_with_all(["expected-output-sha256", "no-backup"]),
        )
        .arg(option(
            "expected-output-sha256",
            "HEX",
            "Replace an existing destination only if its SHA-256 matches",
        ))
        .arg(flag(
            "no-backup",
            "Skip the backup when replacing a destination",
        )),
    )
    .subcommand(
        command(
            "serve",
            "Serve stateful JSON requests over stdin and stdout",
            "Send integer protocol 2, tool and named arguments on every JSON line. Replies follow input order. Keep the process open\n\
            and pass the session_id from project_open as session in subsequent requests.\n\
            Use component_catalog for built-ins and lowercase directions for facing.\n\
            Guard edits with guard.revision and first publication with guard.destination_sha256.\n\
            In project_patch, use waypoints for two ports or a trunk for 2 to 64 ports.\n\
            route_nets (connect_nets) supports bundles, request order, exact taps, hard_limits, forbid_dangling and explain.\n\
            Use metrics_options with metrics in inspect on project_plan and project_patch.\n\
            Use align and distribute in layout_circuit. Placement and routing accept avoid_labels and keepouts.\n\
            Routing accepts quality (legacy or tidy), label_policy (hard or soft) and forbid_unrelated_label_hits.\n\
            Choose route_mode (guided or direct) and corner (auto, hv or vh).\n\
            Read committed signal bits with simulation_explain.\n\
            Close stdin to drain outstanding requests and end all sessions.",
            "Example\n  echo '{\"protocol\":2,\"tool\":\"project_open\",\"arguments\":{\"path\":\"examples/counter.lrs\"}}' | slew-cli serve",
        )
        .arg(option("protocol", "VERSION", "Assert protocol 2 at launch. Each line still requires protocol.").value_parser(["2"]))
        .arg(jobs().default_value("1")),
    )
    .subcommand(config())
}

fn store() -> Arg {
    option(
        "store",
        "DIR",
        "Use this store instead of the configured user directory",
    )
    .value_parser(value_parser!(PathBuf))
}

fn library() -> Command {
    let json = || flag("json", "Print the Protocol 2 JSON response instead of text");
    let allow_local = || {
        flag(
            "allow-local",
            "Also allow literal 127.0.0.1 HTTP and confined file:// sources",
        )
    };
    let reference = || {
        Arg::new("REF")
            .required(true)
            .help("GitHub owner/repo, owner/repo@tag or HTTPS manifest URL")
    };
    group(command(
        "library",
        "Discover and manage circuit and plugin libraries",
        "Manage local libraries and repository sources. Only remote, pull and sync can fetch data.",
        "Examples\n  slew-cli --library-config settings.json library list\n  \
        slew-cli library remote owner/repo --json",
    ))
    .subcommand(command(
        "paths",
        "Show library search paths",
        "Show configured and bundled directories in lookup order.",
        "Example\n  slew-cli library paths",
    ))
    .subcommand(
        command(
            "list",
            "List available libraries",
            "Inspect native circuit exports and ABI 5 Wasm tools.",
            "Example\n  slew-cli library list --kind plugin",
        )
        .arg(
            option("kind", "KIND", "Limit results to one library kind")
                .value_parser(["circuit", "plugin"]),
        ),
    )
    .subcommand(
        command(
            "install",
            "Install a validated library",
            "Atomically install a native project or Wasm module by basename.",
            "Example\n  slew-cli library install cells.lrs --store libraries",
        )
        .arg(path("FILE", "Library file"))
        .arg(store())
        .arg(flag(
            "force",
            "Replace a different library with the same filename",
        )),
    )
    .subcommand(
        command(
            "remove",
            "Remove an installed library",
            "Remove one regular .lrs or .wasm file by basename.",
            "Example\n  slew-cli library remove cells.lrs --store libraries",
        )
        .arg(Arg::new("NAME").required(true).help("Installed basename"))
        .arg(store()),
    )
    .subcommand(
        group(command(
            "repo",
            "Manage saved repository references offline",
            "List or edit sources in an explicit --library-config FILE. No downloads.",
            "Example\n  slew-cli library repo list --library-config preferences.json",
        ))
        .arg(json().global(true))
        .subcommand(command(
            "list",
            "List configured repositories in order",
            "Show references and normalized manifest URLs. Requires --library-config FILE.",
            "Example\n  slew-cli library repo list --library-config preferences.json --json",
        ))
        .subcommand(command(
            "add",
            "Save a remote reference",
            "Append a source unless its manifest URL is already listed (maximum 16). Requires --library-config FILE.",
            "Example\n  slew-cli library repo add owner/repo@v1 --library-config preferences.json",
        ).arg(reference()))
        .subcommand(command(
            "remove",
            "Forget a saved reference",
            "Remove a matching reference or normalized URL. Requires --library-config FILE.",
            "Example\n  slew-cli library repo remove owner/repo@v1 --library-config preferences.json",
        ).arg(reference())),
    )
    .subcommand(
        command(
            "remote",
            "Browse a repository manifest",
            "Fetch one manifest over HTTPS and show module compatibility without installing files.",
            "Example\n  slew-cli library remote owner/repo --query input --json",
        )
        .arg(reference())
        .arg(option("query", "TEXT", "Case-insensitive search of IDs, names, translations, filenames and versions"))
        .arg(allow_local())
        .arg(json()),
    )
    .subcommand(
        command(
            "pull",
            "Install verified modules from a repository",
            "Select --id and --version together, or --all. Each module is verified and published atomically. \
            Identical files are reused. Conflicts stop installation. Projects stay unchanged.",
            "Examples\n  slew-cli library pull owner/repo --id org.slew.input --version 1.0.0 --store libs\n  \
            slew-cli library pull owner/repo@v1 --all --user-store --json",
        )
        .arg(reference())
        .arg(option("id", "ID", "Exact plugin ID").requires("version"))
        .arg(option("version", "VERSION", "Exact plugin version").requires("id"))
        .arg(flag("all", "Install all compatible Wasm entries").conflicts_with("version"))
        .group(ArgGroup::new("selection").args(["id", "all"]).required(true))
        .arg(store())
        .arg(flag("user-store", "Use the libraries directory beside --library-config or in the user configuration directory"))
        .group(ArgGroup::new("destination").args(["store", "user-store"]).required(true))
        .arg(allow_local())
        .arg(json()),
    )
    .subcommand(
        command(
            "sync",
            "Verify or repair a locked official plugin release",
            "Verify all seven official modules. Download only missing or changed modules unless --verify-only is set.",
            "Examples\n  slew-cli library sync --lockfile plugins.lock.json --root stage\n  \
            slew-cli library sync --lockfile plugins.lock.json --verify-only --json",
        )
        .arg(option("lockfile", "FILE", "Reviewed schema-1 release lock").required(true).value_parser(value_parser!(PathBuf)))
        .arg(option("root", "DIR", "Plugin staging root (default lockfile directory)").value_parser(value_parser!(PathBuf)))
        .arg(flag("verify-only", "Check installed modules offline without downloads or writes"))
        .arg(allow_local())
        .arg(json()),
    )
}

fn bundle() -> Command {
    group(command("bundle","Transfer projects with dependencies",
        "Export, inspect or import portable native projects and their validated dependencies.",
        "Example\n  slew-cli bundle inspect board.lrsb"))
    .subcommand(command("export","Create a portable bundle","Export a native project with all required Wasm modules.",
        "Example\n  slew-cli bundle export board.lrs --output board.lrsb")
        .arg(path("PROJECT.lrs","Native project")).arg(output("OUT.lrsb").required(true))
        .arg(flag("include-library-sources","Include the original hash-locked library files"))
        .arg(flag("force","Replace an existing bundle")))
    .subcommand(command("inspect","Inspect a portable bundle","Check hashes, native documents and ABI 5 dependencies without writing files.",
        "Example\n  slew-cli bundle inspect board.lrsb")
        .arg(path("FILE.lrsb","Portable bundle")))
    .subcommand(command("import","Install a portable project","Validate and stage all files before publishing the project last.",
        "Example\n  slew-cli bundle import board.lrsb --output example --dependencies global --store libraries")
        .arg(path("FILE.lrsb","Portable bundle"))
        .arg(option("output","DIR","Destination project directory").required(true).value_parser(value_parser!(PathBuf)))
        .arg(option("dependencies","MODE","Place dependencies beside the project or in a global store").value_parser(["local","global"]).default_value("local"))
        .arg(store()).arg(option("project-name","NAME.lrs","Override the project basename"))
        .arg(flag("force","Replace conflicting files")))
}

fn python() -> Command {
    let force = || flag("force", "Replace existing output files");
    let destination = || {
        option(
            "output",
            "PATH",
            "Write to a file or existing directory and report SHA-256",
        )
        .value_parser(value_parser!(PathBuf))
    };
    group(command(
        "python",
        "Set up a Python workspace or export the SDK and stubs",
        "Create a starter and editor configuration or export individual files without launching Python.",
        "Examples\n  slew-cli python init demo\n  slew-cli python api-index\n  slew-cli python stubs --output demo/typings --force",
    ))
    .subcommand(
        command(
            "init",
            "Create a managed script and Pyright workspace",
            "Create DIR with circuit.py, pyrightconfig.json and typings/slew.pyi. Existing files require --force.",
            "Example\n  slew-cli python init demo\n  slew-cli run demo/circuit.py",
        )
        .arg(path("DIR", "Workspace directory"))
        .arg(force()),
    )
    .subcommand(
        command(
            "stubs",
            "Export slew.pyi for editors and type checkers",
            "Print Python type stubs to stdout or save slew.pyi for editor completion.",
            "Example\n  slew-cli python stubs --output slew.pyi",
        )
        .arg(destination())
        .arg(force()),
    )
    .subcommand(
        command(
            "sdk",
            "Export the standalone slew.py client",
            "Print the standard-library Python 3.10+ client to stdout or save it for import.",
            "Example\n  slew-cli python sdk --output slew.py",
        )
        .arg(destination())
        .arg(force()),
    )
    .subcommand(
        command(
            "api-index",
            "Export a compact Markdown API index derived from slew.pyi",
            "Print a concise overview of public Python SDK entry points, core classes and slew.pyi line numbers without launching Python.",
            "Example\n  slew-cli python api-index --output slew-api-index.md",
        )
        .arg(destination())
        .arg(force()),
    )
}

fn inspect() -> Command {
    let mut cmd = group(command(
        "inspect",
        "Inspect files, circuits and component definitions",
        "Read project data or component schemas without opening a persistent session.",
        "Examples\n  \
        slew-cli inspect check examples/counter.lrs\n  \
        slew-cli inspect geometry --kind Pin --facing west\n  \
        slew-cli inspect catalog --wasm plugins/course/course.wasm",
    ))
    .subcommand(
        command(
            "file",
            "Decode native project metadata and contents",
            "Read a binary .lrs file as diagnostic JSON, including circuits and plugin dependencies.",
            "Example\n  slew-cli inspect file examples/counter.lrs --output counter.json",
        )
        .arg(path("FILE", "Native .lrs project"))
        .arg(output("JSON")),
    );
    for leaf in [
        command(
            "check",
            "Find electrical, hierarchy and plugin problems",
            "Check wiring, circuit hierarchy, combinational feedback and Wasm dependencies.\n\
            Read data.ok and the diagnostics to identify circuit errors.",
            "Example\n  slew-cli inspect check examples/register-file.lrs --scope hierarchy --detail all",
        )
        .arg(option("scope", "SCOPE", "Check definitions separately or follow instances from --circuit (hierarchy defaults to main)")
            .value_parser(["definition", "hierarchy"]).default_value("definition"))
        .arg(
            option(
                "detail",
                "DETAIL",
                "Include electrical witnesses, structural cycles or both",
            )
            .value_parser(["ports", "cycles", "all"]),
        ),
        command(
            "netlist",
            "Trace logical nets, ports and hierarchy",
            "List logical connections, splitter bit aliases, clocks and circuit hierarchy.",
            "Example\n  slew-cli inspect netlist examples/adder.lrs",
        )
        .arg(flag("include-bits", "List splitter bit aliases"))
        .arg(flag(
            "include-wires",
            "Include wire membership and portless nets",
        )),
        command(
            "metrics",
            "Measure wiring and inspect component layout",
            "Report wire counts, Manhattan lengths, crossings, tunnels and longest nets.\n\
            Locate overlaps, wire collisions, dangling ends, open ports and crossings.\n\
            Omit --circuit to measure all circuit definitions.",
            "Example\n  slew-cli inspect metrics examples/counter.lrs --circuit Counter",
        )
        .arg(
            option("labels", "MODE", "Inspect label collisions using estimates or host fonts")
                .value_parser(["none", "estimated", "measured"]),
        )
        .arg(flag("quality", "Count bends, departures and endpoint detours before pagination"))
        .arg(option("text-scope", "SCOPE", "Inspect document labels or static scene text").value_parser(["document","static"]).requires("labels"))
        .arg(option("nets", "COUNT", "Select all nets (default) or the first ten").value_parser(["top10", "all"]))
        .arg(
            option("sort", "KEY", "Rank descending by wire length (default), span or a quality metric")
                .value_parser(["span", "wire_length","bends","backtracks","forward_backtracks","non_normal_departures","detour_ratio","length_over_span"]),
        )
        .arg(option("net-limit", "N", "Maximum ranked nets per sheet (1 to 4096)")
             .value_parser(value_parser!(u32).range(1..=4096)))
        .arg(option("net-cursor", "TOKEN", "Continue one circuit with its next_cursor").requires("circuit")),
    ] {
        cmd = cmd.subcommand(
            leaf.arg(path("FILE", "Project to inspect"))
                .arg(circuit("circuit")),
        );
    }
    cmd.subcommand(
        command(
            "catalog",
            "List built-in components or describe a Wasm plugin",
            "List component properties, behavior and default ports. Measure configured ports with inspect geometry. Supply --wasm to inspect a plugin manifest.",
            "Examples\n  slew-cli inspect catalog --kind RAM --compact\n  slew-cli inspect catalog --wasm plugins/course/course.wasm",
        )
        .arg(option("kind", "NAME", "Filter by built-in name or alias (case insensitive)").conflicts_with("wasm"))
        .arg(flag("compact", "Show defaults and omit font, color and label schemas").conflicts_with("wasm"))
        .arg(
            option("wasm", "PLUGIN.wasm", "Inspect this module")
                .value_parser(value_parser!(PathBuf)),
        ),
    )
    .subcommand(
        command(
            "geometry",
            "Measure a component before placement",
            "Return body, label and visual bounds and port offsets relative to the anchor at [0, 0]. Choose a built-in, a Wasm tool or a circuit definition.",
            "Examples\n  \
            slew-cli inspect geometry --kind 'AND Gate' --props '{\"inputs\":5,\"size\":\"Wide\"}'\n  \
            slew-cli inspect geometry --wasm plugins/input/input.wasm --tool keyboard\n  \
            slew-cli inspect geometry --project examples/counter.lrs --circuit Counter --facing north",
        )
        .group(ArgGroup::new("component").args(["kind", "wasm", "project"]).required(true))
        .arg(option("labels", "MODE", "Use estimates (default) or measure ink using host fonts").value_parser(["estimated", "measured"]))
        .arg(option("kind", "NAME", "Built-in name or alias from inspect catalog"))
        .arg(flag("variants", "Enumerate orientation variants, current first"))
        .arg(option("peers", "JSON", "Port and relative target pairs for variant estimates").requires("variants"))
        .arg(option("locks", "JSON", "Orientation fields to hold fixed").requires("variants"))
        .arg(option("props", "JSON", "Property overrides as a JSON object").conflicts_with("project"))
        .arg(option("wasm", "PLUGIN.wasm", "Plugin module").requires("tool"))
        .arg(option("tool", "ID", "Tool ID from the plugin catalog").requires("wasm"))
        .arg(option("facing", "SIDE", "Orientation").value_parser(["east", "south", "west", "north"]))
        .arg(option("project", "FILE", "Project containing the subcircuit")
            .value_parser(value_parser!(PathBuf)).requires("circuit"))
        .arg(circuit("circuit").requires("project")),
    )
}

fn render() -> Command {
    command(
        "render",
        "Render a circuit or symbol to a PNG without a display",
        "Export a native project as a static PNG or capture a simulated frame.\n\
        Fit the circuit inside the requested pixel dimensions, or set a fixed zoom.\n\
        Use --ticks 0 to capture the initial simulation state.",
        "Examples\n  \
        slew-cli render examples/counter.lrs --ticks 6 --output counter.png\n  \
        slew-cli render board.lrs --circuit ALU --appearance --theme dark --output alu.png\n  \
        slew-cli render board.lrs --focus '{\"diagnostics\":true}' --overlays '{\"layout\":[\"unconnected_ports\"]}' --output ports.png",
    )
    .arg(path("FILE", "Native .lrs project"))
    .arg(output("OUT.png").required(true))
    .arg(circuit("circuit"))
    .arg(flag(
        "appearance",
        "Show the symbol and its interface ports",
    ))
    .arg(option("theme", "MODE", "Canvas theme").value_parser(["light", "dark"]))
    .arg(option("scheme", "NAME", "Color scheme").value_parser([
        "default",
        "ayu",
        "gruvbox",
        "nord",
        "catppuccin",
        "solarized",
    ]))
    .arg(option("language", "LANG", "Generated label language").value_parser(["en", "zh-CN"]))
    .arg(
        option(
            "scale",
            "F32",
            "Pixels per logical point (0.25 to 8, default 1)",
        )
        .value_parser(value_parser!(f32)),
    )
    .arg(
        option("zoom", "PERCENT", "Fixed camera zoom, e.g. 150 for 1.5x")
            .value_parser(value_parser!(f32)),
    )
    .arg(option("width", "PX", "PNG width in pixels").value_parser(value_parser!(u32)))
    .arg(option("height", "PX", "PNG height in pixels").value_parser(value_parser!(u32)))
    .arg(
        option("padding", "F32", "World-space margin (default 40)")
            .value_parser(value_parser!(f32)),
    )
    .arg(flag("no-grid", "Hide the background grid"))
    .arg(option("focus", "JSON", "Frame components, endpoints, a world region or diagnostics before padding").conflicts_with("appearance"))
    .arg(option("overlays", "JSON", "Show layout or electrical diagnostics, highlight_components, highlight_nets or highlight_boxes").conflicts_with("appearance"))
    .arg(option("memory-views", "JSON", "Show eight words per RAM from a chosen address with --simulate or --ticks").conflicts_with("appearance"))
    .arg(flag("simulate", "Show live signals and plugin displays"))
    .arg(
        option(
            "ticks",
            "N",
            "Advance N ticks before export (implies --simulate)",
        )
        .value_parser(value_parser!(u64)),
    )
    .arg(flag("force", "Replace an existing PNG"))
}

fn sim() -> Command {
    let evaluation = [
        option(
            "fixed-inputs",
            "JSON",
            "Object mapping input labels or IDs to fixed values",
        ),
        option(
            "vectors",
            "JSON",
            "Array of assignments for all free inputs with --strategy vectors",
        ),
        option(
            "four-state-corners",
            "BOOL",
            "Include X and E corners in generated vectors (default false)",
        )
        .num_args(0..=1)
        .default_missing_value("true")
        .value_parser(value_parser!(bool)),
        option(
            "max-evaluated",
            "N",
            "Cap all planned vectors combined (1 to 262144)",
        )
        .value_parser(value_parser!(u64)),
        flag(
            "plan-only",
            "Validate and estimate the sweep without evaluating inputs",
        ),
    ];
    group(command(
        "sim",
        "Run simulations and verify circuit behavior",
        "Run a fresh simulation from a project or a JSON test specification. Use serve for\n\
        interactive state, checkpoints and forks.",
        "Examples\n  \
        slew-cli sim run examples/counter.lrs --ticks 6\n  \
        slew-cli sim test suite.json --jobs 4",
    ))
    .subcommand(
        command(
            "run",
            "Advance settled clock ticks and watch signals",
            "Open a fresh simulation and stop at a breakpoint, tick limit or matching condition.\n\
            Return counters, stop reason and selected signals. JSON options take inline values.",
            "Examples\n  \
            slew-cli sim run examples/counter.lrs --ticks 6 --watch '[3]' --sample-every 1\n  \
            slew-cli sim run examples/counter.lrs --ticks 16 --until '{\"target\":3,\"op\":\"eq\",\"value\":3}'",
        )
        .arg(path("FILE", "Project to simulate"))
        .arg(circuit("circuit"))
        .arg(
            option(
                "ticks",
                "N",
                "Tick limit (default 1, required with --until, maximum 1000000)",
            )
            .value_parser(value_parser!(u64)),
        )
        .arg(option(
            "watch",
            "JSON",
            "Array of signal labels, IDs or target objects",
        ))
        .arg(option(
            "until",
            "JSON",
            "Required predicate checked at settled boundaries, including tick zero",
        ))
        .arg(
            option("require-match", "BOOL", "Fail on an unmet --until deadline (default true)").value_parser(value_parser!(bool)),
        )
        .arg(
            option("sample-every", "N", "Record watched signals every N ticks")
                .value_parser(value_parser!(u64)),
        )
        .arg(option("trace-window","N","Keep the last N watched samples").value_parser(value_parser!(u64)))
        .arg(option("state-scope","SCOPE","Full state scope with --include-state (default selected)").value_parser(["root","selected"]))
        .arg(option("observe","JSON","Filter scoped signal issues"))
        .arg(option("capture","JSON",r#"Record bounded watches or abnormal changes, e.g. {"watch":[3],"edge_summary":true,"max_edges":64,"include_table":true}"#))
        .arg(option("path","JSON","Instance path for watches and observations"))
        .arg(flag("include-state", "Return the full final state"))
        .arg(flag("ignore-breakpoints","Continue past breakpoint hits to a predicate or tick limit"))
        .arg(option(
            "vcd",
            "JSON",
            r#"Waveform options, e.g. {"output":"trace.vcd","signals":[3]}"#,
        )),
    )
    .subcommand(
        command(
            "inspect",
            "Inspect live components and pulse counters",
            "Open a fresh simulation, optionally advance ticks, then trigger a Reset Pulse and inspect the selected instance.",
            r#"Example
  slew-cli sim inspect board.lrs --ticks 4 --trigger-reset-pulse '{"label":"Reset"}'"#,
        )
        .arg(path("FILE", "Project to simulate"))
        .arg(circuit("circuit"))
        .arg(option("ticks","N","Advance this many ticks before inspection").value_parser(value_parser!(u64)))
        .arg(option("trigger-reset-pulse","JSON","Reset Pulse target with optional instance path"))
        .arg(option("path","JSON","Instance path for inspection"))
    )
    .subcommand(
        command(
            "test",
            "Run a testbench or parallel test batch",
            "Read a JSON object with \"protocol\":2, a project path and either steps or cases. Relative paths\n\
            start at --root or the working directory. Failed assertions exit nonzero.",
            "Example\n  slew-cli sim test suite.json --jobs 4 --fail-fast",
        )
        .arg(path("SPEC.json", "Test or batch specification"))
        .arg(option("trace-window","N","Keep the last N watched samples").value_parser(value_parser!(u64)))
        .arg(option("results","MODE","Select batch case results").value_parser(["all","failures"]))
        .arg(jobs())
        .arg(flag(
            "fail-fast",
            "Stop scheduling batch cases after a failure",
        )),
    )
    .subcommand(
        command(
            "truth-table",
            "Evaluate combinational input vectors",
            "Sweep binary inputs or supply explicit vectors. The evaluation budget defaults to\n\
            --max-rows for all rows and 262144 for abnormal rows.",
            "Example\n  \
            slew-cli sim truth-table examples/adder.lrs --strategy vectors --vectors '[{\"A\":5,\"B\":3}]'",
        )
        .arg(path("FILE", "Combinational project"))
        .arg(circuit("circuit"))
        .args(evaluation.clone())
        .arg(option("strategy","MODE","Evaluation strategy (default binary)").value_parser(["binary","vectors"]))
        .arg(option("rows","MODE","Emit all rows or only abnormal outputs").value_parser(["all","abnormal"]))
        .arg(option("issues","JSON","Array of x or e output states"))
        .arg(option("max-rows", "N", "Maximum returned rows (1 to 4096, default 1024)")
            .value_parser(value_parser!(u64))),
    )
    .subcommand(
        command(
            "equivalence",
            "Compare two combinational circuits",
            "Check every binary assignment by default. Choose sampled or vectors explicitly\n\
            for partial coverage. The total evaluation budget defaults to 262144.\n\
            Choose a second circuit in FILE_A with --circuit-b or supply FILE_B.",
            "Examples\n  \
            slew-cli sim equivalence design.lrs --circuit-a Flat --circuit-b Hierarchy\n  \
            slew-cli sim equivalence before.lrs after.lrs --strategy sampled --samples 4096 --seed 1",
        )
        .visible_alias("equiv")
        .arg(path("FILE_A", "First project"))
        .arg(path("FILE_B", "Optional second project").required(false))
        .arg(circuit("circuit-a"))
        .arg(circuit("circuit-b").required_unless_present("FILE_B"))
        .args(evaluation)
        .arg(option("strategy","MODE","Evaluation strategy (default binary)").value_parser(["binary","sampled","vectors"]))
        .arg(option("match","MODE","Pin matching mode (default labels)").value_parser(["labels","order","explicit"]))
        .arg(option("pin-map","JSON","Explicit A to B input and output mappings"))
        .arg(option("max-counterexamples","N","Stop after 1 to 256 differences").value_parser(value_parser!(u64)))
        .arg(
            option(
                "samples",
                "N",
                "Random vectors with --strategy sampled (default 16384)",
            )
            .value_parser(value_parser!(u64)),
        )
        .arg(option("seed", "N", "Sampling seed (default 1)").value_parser(value_parser!(u64))),
    )
}

fn config() -> Command {
    group(command(
        "config",
        "Inspect and edit desktop preferences",
        "Read or patch v23 preferences in an explicitly chosen configuration file.",
        "Examples\n  slew-cli config catalog\n  slew-cli config get preferences.json",
    ))
    .subcommand(command(
        "catalog",
        "List editable preference keys",
        "Show v23 preference names, defaults and allowed values.",
        "Example\n  slew-cli config catalog",
    ))
    .subcommand(
        command(
            "get",
            "Read a preference file and its SHA-256",
            "Return editable preferences and the disk revision for a later patch.",
            "Example\n  slew-cli config get preferences.json",
        )
        .arg(path("CONFIG_FILE", "Preferences file")),
    )
    .subcommand(
        command(
            "patch",
            "Preview or apply a preference patch",
            "Read a JSON object with an ops array of key/value changes and optional expected_sha256.\n\
            Choose --dry-run to validate without writing or --apply to commit.",
            "Example\n  slew-cli config patch preferences.json --ops changes.json --dry-run",
        )
        .arg(path("CONFIG_FILE", "Preferences file"))
        .arg(
            option("ops", "PATCH.json", "Read changes from this file")
                .value_parser(value_parser!(PathBuf))
                .required(true),
        )
        .arg(flag("dry-run", "Validate without writing"))
        .arg(flag("apply", "Commit the changes"))
        .group(
            ArgGroup::new("action")
                .args(["dry-run", "apply"])
                .required(true),
        ),
    )
}
