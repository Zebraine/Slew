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
        "logisim-cli",
        "Build, inspect and simulate Logisim projects",
        "Build, inspect and simulate Logisim projects without a desktop.\n\
        Commands return JSON. Use <command> --help for options and examples.",
        "Examples\n  \
        logisim-cli inspect metrics examples/cli/counter.lrs\n  \
        logisim-cli sim run examples/cli/counter.lrs --ticks 6 --watch '[3]'\n  \
        logisim-cli run build.py -- --verify",
    ))
    .bin_name("logisim-cli")
    .disable_help_subcommand(true)
    .arg(
        option(
            "root",
            "DIR",
            "Confine service file paths to this directory",
        )
        .value_parser(value_parser!(PathBuf)),
    )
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
            "Run Python 3.10+ with logisim_cli on PYTHONPATH and an authenticated local bridge.\n\
            Use logisim_cli.managed() in the script. The interpreter has your OS permissions.\n\
            Script output and exit status are captured in the JSON response.",
            "Examples\n  logisim-cli run build.py --timeout 60\n  logisim-cli run build.py -- --verify",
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
    .subcommand(inspect())
    .subcommand(sim())
    .subcommand(
        command(
            "convert",
            "Convert project formats or migrate a legacy JSON project",
            "Write a copy in the format selected by the output extension (.lrs or .circ).\n\
            Use --migrate-legacy for a JSON .lrs source and a new binary .lrs destination.",
            "Examples\n  \
            logisim-cli convert old.circ --output project.lrs\n  \
            logisim-cli convert --migrate-legacy old.lrs --output new.lrs",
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
            "Replace an existing destination only at this revision",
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
            "Send one JSON object per line. Replies follow input order. Keep the process open\n\
            and pass the session_id from project_open as session in subsequent requests.\n\
            Close stdin to drain outstanding requests and end all sessions.",
            "Example\n  echo '{\"tool\":\"project_open\",\"arguments\":{\"path\":\"examples/cli/counter.lrs\"}}' | logisim-cli serve",
        )
        .arg(jobs().default_value("1")),
    )
    .subcommand(config())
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
        "Examples\n  logisim-cli python init demo\n  logisim-cli python stubs --output demo/typings",
    ))
    .subcommand(
        command(
            "init",
            "Create a managed script and Pyright workspace",
            "Create DIR with circuit.py, pyrightconfig.json and typings/logisim_cli.pyi. Existing files require --force.",
            "Example\n  logisim-cli python init demo\n  logisim-cli run demo/circuit.py",
        )
        .arg(path("DIR", "Workspace directory"))
        .arg(force()),
    )
    .subcommand(
        command(
            "stubs",
            "Export logisim_cli.pyi for editors and type checkers",
            "Print Python type stubs to stdout or save logisim_cli.pyi for editor completion.",
            "Example\n  logisim-cli python stubs --output logisim_cli.pyi",
        )
        .arg(destination())
        .arg(force()),
    )
    .subcommand(
        command(
            "sdk",
            "Export the standalone logisim_cli.py client",
            "Print the standard-library Python 3.10+ client to stdout or save it for import.",
            "Example\n  logisim-cli python sdk --output logisim_cli.py",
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
        logisim-cli inspect check examples/cli/counter.lrs\n  \
        logisim-cli inspect catalog --wasm plugins/course/course.wasm",
    ))
    .subcommand(
        command(
            "file",
            "Decode native project metadata and contents",
            "Read a binary .lrs file as diagnostic JSON, including circuits and plugin dependencies.",
            "Example\n  logisim-cli inspect file examples/cli/counter.lrs --output counter.json",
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
            "Example\n  logisim-cli inspect check examples/cli/register-file.lrs",
        ),
        command(
            "netlist",
            "Trace logical nets, ports and hierarchy",
            "List logical connections, splitter bit aliases, clocks and circuit hierarchy.",
            "Example\n  logisim-cli inspect netlist examples/cli/adder.lrs",
        ),
        command(
            "metrics",
            "Measure wire length, crossings and tunnels",
            "Report wire counts, Manhattan lengths, orthogonal crossings, tunnels and longest nets.\n\
            Omit --circuit to measure all circuit definitions.",
            "Example\n  logisim-cli inspect metrics examples/cli/counter.lrs --circuit Counter",
        ),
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
            "List component types and property schemas. Supply a Wasm module to inspect its\n\
            manifest, ports, actions and properties.",
            "Example\n  logisim-cli inspect catalog --wasm plugins/course/course.wasm",
        )
        .arg(
            option("wasm", "PLUGIN.wasm", "Inspect this module")
                .value_parser(value_parser!(PathBuf)),
        ),
    )
}

fn sim() -> Command {
    let fixed = option(
        "fixed-inputs",
        "JSON",
        "Object mapping input labels or IDs to fixed values",
    );
    group(command(
        "sim",
        "Run simulations and verify circuit behavior",
        "Run a fresh simulation from a project or a JSON test specification. Use serve for\n\
        interactive state, checkpoints and forks.",
        "Examples\n  \
        logisim-cli sim run examples/cli/counter.lrs --ticks 6\n  \
        logisim-cli sim test suite.json --jobs 4",
    ))
    .subcommand(
        command(
            "run",
            "Advance settled clock ticks and watch signals",
            "Open a fresh simulation and stop at a tick limit or a matching condition.\n\
            Return counters, stop reason and selected signals. JSON options take inline values.",
            "Examples\n  \
            logisim-cli sim run examples/cli/counter.lrs --ticks 6 --watch '[3]' --sample-every 1\n  \
            logisim-cli sim run examples/cli/counter.lrs --until '{\"target\":3,\"op\":\"eq\",\"value\":3}'",
        )
        .arg(path("FILE", "Project to simulate"))
        .arg(circuit("circuit"))
        .arg(
            option("mode", "MODE", "Execution mode")
                .value_parser(["auto", "stable", "event"])
                .default_value("auto"),
        )
        .arg(
            option(
                "ticks",
                "N",
                "Tick limit (default 1, or 1000000 with --until)",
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
            "Stop predicate evaluated at settled boundaries",
        ))
        .arg(
            option("sample-every", "N", "Record watched signals every N ticks")
                .value_parser(value_parser!(u64)),
        )
        .arg(flag("include-state", "Return the full final state"))
        .arg(option(
            "vcd",
            "JSON",
            r#"Waveform options, e.g. {"output":"trace.vcd","signals":[3]}"#,
        )),
    )
    .subcommand(
        command(
            "test",
            "Run a testbench or parallel test batch",
            "Read a JSON object with a project path and either steps or cases. Relative paths\n\
            start at --root or the working directory. Failed assertions exit nonzero.",
            "Example\n  logisim-cli sim test suite.json --jobs 4 --fail-fast",
        )
        .arg(path("SPEC.json", "Test or batch specification"))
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
            "Sweep binary inputs or supply explicit vectors to the 64-lane bit-sliced evaluator.",
            "Example\n  \
            logisim-cli sim truth-table examples/cli/adder.lrs --vectors '[{\"A\":5,\"B\":3}]'",
        )
        .arg(path("FILE", "Combinational project"))
        .arg(circuit("circuit"))
        .arg(fixed.clone())
        .arg(option(
            "vectors",
            "JSON",
            "Array of assignments for all free inputs",
        ))
        .arg(
            option(
                "limit",
                "N",
                "Maximum exhaustive rows (1 to 4096, default 1024)",
            )
            .value_parser(value_parser!(u64)),
        ),
    )
    .subcommand(
        command(
            "equiv",
            "Compare two combinational circuits",
            "Check all binary assignments for up to 16 free bits, or sample larger inputs.\n\
            Choose a second circuit in FILE_A with --circuit-b or supply FILE_B.",
            "Examples\n  \
            logisim-cli sim equiv design.lrs --circuit-a Flat --circuit-b Hierarchy\n  \
            logisim-cli sim equiv before.lrs after.lrs --samples 4096 --seed 1",
        )
        .arg(path("FILE_A", "First project"))
        .arg(path("FILE_B", "Optional second project").required(false))
        .arg(circuit("circuit-a"))
        .arg(circuit("circuit-b").required_unless_present("FILE_B"))
        .arg(fixed)
        .arg(
            option(
                "samples",
                "N",
                "Random samples for wide circuits (default 16384)",
            )
            .value_parser(value_parser!(u64)),
        )
        .arg(option("seed", "N", "Sampling seed (default 1)").value_parser(value_parser!(u64)))
        .arg(
            option(
                "four-state-corners",
                "BOOL",
                "Include X and E corner cases (default true)",
            )
            .value_parser(value_parser!(bool)),
        ),
    )
}

fn config() -> Command {
    group(command(
        "config",
        "Inspect and edit portable desktop preferences",
        "Read or patch portable v19 preferences in an explicitly chosen configuration file.",
        "Examples\n  logisim-cli config catalog\n  logisim-cli config get preferences.json",
    ))
    .subcommand(command(
        "catalog",
        "List portable preference keys",
        "Show portable v19 preference names, defaults and allowed values.",
        "Example\n  logisim-cli config catalog",
    ))
    .subcommand(
        command(
            "get",
            "Read a preference file and its SHA-256",
            "Return portable preferences and the disk revision for a later patch.",
            "Example\n  logisim-cli config get preferences.json",
        )
        .arg(path("CONFIG_FILE", "Preferences file")),
    )
    .subcommand(
        command(
            "patch",
            "Preview or apply a preference patch",
            "Read a JSON object with an ops array of key/value changes and optional expected_sha256.\n\
            Choose --dry-run to validate without writing or --apply to commit.",
            "Example\n  logisim-cli config patch preferences.json --ops changes.json --dry-run",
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
