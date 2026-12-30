#![forbid(unsafe_code)]

mod cli_app;
mod registry_cli;

use clap::{ArgMatches, error::ErrorKind};
use serde_json::{Value, json};
use slew_cli::{Error, Patch, Request, Result, Service, cli, io, python, script, wire_envelope};
use std::{
    ffi::OsString,
    io::{BufReader, Write},
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

fn host(args: &ArgMatches) -> Result<Service> {
    let mut service = match args.get_one::<PathBuf>("root") {
        Some(root) => Service::with_root(root)?,
        None => Service::default(),
    };
    if let Some(path) = args.get_one::<PathBuf>("wasm-cache") {
        service = service.with_wasm_cache(path)?;
    }
    if let Some(path) = args.get_one::<PathBuf>("library-config") {
        service = service.with_library_config(path)?;
    }
    service.with_memory_limit_mib(*args.get_one::<u32>("memory-limit-mib").unwrap() as usize)
}

fn path(args: &ArgMatches, key: &str) -> PathBuf {
    args.get_one::<PathBuf>(key).expect("required path").clone()
}

fn circuit(args: &ArgMatches, key: &str) -> Option<Value> {
    args.get_one::<String>(key).map(|s| {
        s.parse::<u64>()
            .map_or_else(|_| s.as_str().into(), Into::into)
    })
}

// One service per invocation. Dropping it releases the project and any runtime,
// including on validation errors. Only serve and run expose live sessions.
fn open(service: &mut Service, path: PathBuf) -> Result<String> {
    let data = service.call(Request::ProjectOpen { path })?;
    Ok(data["session_id"]
        .as_str()
        .expect("opened session")
        .to_owned())
}

fn inspect(service: &mut Service, args: &ArgMatches) -> Result<Value> {
    let (cmd, args) = args.subcommand().unwrap();
    match cmd {
        "file" => service.inspect_lrs(
            &path(args, "FILE"),
            args.get_one::<PathBuf>("output").map(PathBuf::as_path),
        ),
        "catalog" => service.call(match args.get_one::<PathBuf>("wasm") {
            Some(path) => Request::PluginCatalog { path: path.clone() },
            None => Request::ComponentCatalog {
                wasm: None,
                kind: args.get_one::<String>("kind").cloned(),
                compact: args.get_flag("compact"),
            },
        }),
        "geometry" => {
            let mut fields = json!({});
            for key in ["kind", "wasm", "tool", "facing", "labels"] {
                if let Some(value) = args.get_one::<String>(key) {
                    fields[key] = value.as_str().into();
                }
            }
            if let Some(props) = args.get_one::<String>("props") {
                fields["properties"] = io::parse_json(props.as_bytes()).map_err(Error::invalid)?;
            }
            if let Some(project) = args.get_one::<PathBuf>("project") {
                fields["session"] = open(service, project.clone())?.into();
                fields["circuit"] = json!(circuit(args, "circuit"));
            }
            let method = if args.get_flag("variants") {
                for key in ["peers", "locks"] {
                    if let Some(arg) = args.get_one::<String>(key) {
                        fields[key] = io::parse_json(arg.as_bytes()).map_err(Error::invalid)?;
                    }
                }
                "geometry_variants"
            } else {
                "component_geometry"
            };
            service.call(Request::from_arguments(method, fields)?)
        }
        _ => {
            let session = open(service, path(args, "FILE"))?;
            let circuit = circuit(args, "circuit");
            service.call(match cmd {
                "check" => Request::ProjectCheck {
                    session,
                    circuit,
                    scope: match args.get_one::<String>("scope").map(String::as_str) {
                        Some("hierarchy") => slew_cli::CheckScope::Hierarchy,
                        _ => slew_cli::CheckScope::Definition,
                    },
                    detail: args.get_one::<String>("detail").cloned(),
                },
                "metrics" => {
                    let mut fields = json!({"session":session});
                    if let Some(selector) = circuit {
                        fields["circuit"] = selector;
                    }
                    if args.get_flag("quality") {
                        fields["quality"] = true.into();
                    }
                    for key in ["labels", "nets", "sort", "net-cursor", "text-scope"] {
                        if let Some(value) = args.get_one::<String>(key) {
                            fields[key.replace('-', "_")] = value.as_str().into();
                        }
                    }
                    if let Some(limit) = args.get_one::<u32>("net-limit") {
                        fields["net_limit"] = (*limit).into();
                    }
                    Request::from_arguments("project_metrics", fields)?
                }
                "netlist" => Request::ProjectNetlist {
                    session,
                    circuit,
                    query: slew_cli::NetlistQuery {
                        include_wires: args.get_flag("include-wires"),
                        include_bits: args.get_flag("include-bits"),
                        ..Default::default()
                    },
                },
                _ => unreachable!(),
            })
        }
    }
}

fn library(service: &mut Service, args: &ArgMatches) -> Result<Value> {
    let (cmd, args) = args.subcommand().unwrap();
    let store = || args.get_one::<PathBuf>("store").map(PathBuf::as_path);
    match cmd {
        "paths" => Ok(service.library_paths()),
        "list" => service.call(Request::LibraryCatalog {
            session: None,
            kind: args
                .get_one::<String>("kind")
                .map(|kind| match kind.as_str() {
                    "plugin" => slew_cli::LibraryKind::Plugin,
                    _ => slew_cli::LibraryKind::Circuit,
                }),
        }),
        "install" => service.install_library(&path(args, "FILE"), store(), args.get_flag("force")),
        "remove" => service.remove_library(args.get_one::<String>("NAME").unwrap(), store()),
        _ => unreachable!(),
    }
}

fn bundle(service: &mut Service, args: &ArgMatches) -> Result<Value> {
    let (cmd, args) = args.subcommand().unwrap();
    let request = match cmd {
        "export" => Request::ProjectExportBundle {
            session: open(service, path(args, "PROJECT.lrs"))?,
            output: path(args, "output"),
            include_library_sources: args.get_flag("include-library-sources"),
            force: args.get_flag("force"),
        },
        "inspect" => Request::BundleInspect {
            path: path(args, "FILE.lrsb"),
        },
        "import" => Request::BundleImport(slew_cli::BundleImport {
            path: path(args, "FILE.lrsb"),
            destination_dir: path(args, "output"),
            mode: match args.get_one::<String>("dependencies").unwrap().as_str() {
                "global" => slew_cli::DependencyMode::Global,
                _ => slew_cli::DependencyMode::Local,
            },
            store_dir: args.get_one::<PathBuf>("store").cloned(),
            project_name: args.get_one::<String>("project-name").cloned(),
            force: args.get_flag("force"),
        }),
        _ => unreachable!(),
    };
    service.call(request)
}

fn config(service: &mut Service, args: &ArgMatches) -> Result<Value> {
    let (cmd, args) = args.subcommand().unwrap();
    service.call(match cmd {
        "catalog" => Request::SettingsCatalog {},
        "get" => Request::SettingsGet {
            config: path(args, "CONFIG_FILE"),
        },
        "patch" => {
            let ops = service.resolve_path(&path(args, "ops"))?;
            let patch = Patch::from_bytes(&io::read(&ops)?)?;
            Request::SettingsPatch {
                config: path(args, "CONFIG_FILE"),
                dry_run: args.get_flag("dry-run"),
                ops: patch.ops,
                expected_sha256: patch.expected_sha256,
            }
        }
        _ => unreachable!(),
    })
}

fn convert(service: &mut Service, args: &ArgMatches) -> Result<Value> {
    let input = path(args, "INPUT");
    let output = path(args, "output");
    if args.get_flag("migrate-legacy") {
        return service.migrate_lrs(&input, &output);
    }
    let session = open(service, input)?;
    service.call(Request::ProjectConvert {
        session,
        output,
        guard: slew_cli::Guard {
            destination_sha256: args.get_one::<String>("expected-output-sha256").cloned(),
            ..Default::default()
        },
        backup: !args.get_flag("no-backup"),
    })
}

fn test(service: &mut Service, args: &ArgMatches) -> Result<Value> {
    let bytes = io::read(&service.resolve_path(&path(args, "SPEC.json"))?)?;
    let (tool, mut spec) = slew_cli::decode_suite(&bytes)?;
    let fields = spec
        .as_object_mut()
        .ok_or_else(|| Error::invalid("Expected a test spec object."))?;
    if fields.contains_key("session") {
        return Err(Error::invalid(
            "Specify a project path instead of a session.",
        ));
    }
    let file = fields
        .remove("path")
        .and_then(|p| p.as_str().map(PathBuf::from))
        .ok_or_else(|| Error::invalid("Tests require a project path."))?;
    if let Some(n) = args.get_one::<u64>("trace-window") {
        fields.insert("trace_window".into(), (*n).into());
    }
    if let Some(mode) = args.get_one::<String>("results") {
        fields.insert("results".into(), mode.clone().into());
    }
    if tool == "simulation_batch" {
        if let Some(n) = args.get_one::<u32>("jobs") {
            spec["jobs"] = (*n).into();
        }
        if args.get_flag("fail-fast") {
            spec["fail_fast"] = true.into();
        }
    }
    spec["session"] = open(service, file)?.into();
    service.call(Request::from_arguments(tool, spec)?)
}

fn render(service: &mut Service, args: &ArgMatches) -> Result<Value> {
    let session = open(service, path(args, "FILE"))?;
    let mut fields = json!({
        "session":session, "output":path(args, "output"),
        "appearance":args.get_flag("appearance"), "show_grid":!args.get_flag("no-grid"),
        "force":args.get_flag("force")
    });
    let selector = circuit(args, "circuit");
    if let Some(circuit) = &selector {
        fields["circuit"] = circuit.clone();
    }
    for key in ["theme", "scheme", "language"] {
        if let Some(value) = args.get_one::<String>(key) {
            fields[key] = value.as_str().into();
        }
    }
    for key in ["width", "height"] {
        if let Some(value) = args.get_one::<u32>(key) {
            fields[key] = (*value).into();
        }
    }
    for key in ["scale", "padding", "zoom"] {
        if let Some(&value) = args.get_one::<f32>(key) {
            fields[key] = if key == "zoom" { value / 100. } else { value }.into();
        }
    }
    for key in ["focus", "overlays", "memory-views"] {
        if let Some(value) = args.get_one::<String>(key) {
            fields[key.replace('-', "_")] = io::json_option(value)?;
        }
    }
    let request = Request::from_arguments("project_render", fields)?;
    let ticks = args.get_one::<u64>("ticks").copied();
    if args.get_flag("simulate") || ticks.is_some() {
        let state = service.call(Request::SimulationOpen {
            capture: None,
            options: Default::default(),
            session: session.clone(),
            circuit: selector,
        })?;
        if let Some(message) = state["fault"]["message"].as_str() {
            let mut error = Error::new("invalid_state", message);
            error.details = state;
            return Err(error);
        }
        if let Some(ticks) = ticks.filter(|t| *t > 0) {
            let result = service.call(Request::from_arguments(
                "simulation_run",
                json!({"session":session,"ticks":ticks,"stop_on_breakpoint":false}),
            )?)?;
            if result["stop_reason"] != "tick_limit" {
                let mut error = Error::new(
                    "invalid_state",
                    "Simulation stopped before settling the requested frame.",
                );
                error.details = result;
                return Err(error);
            }
        }
    }
    service.call(request)
}

fn sim(service: &mut Service, args: &ArgMatches) -> Result<Value> {
    let (cmd, args) = args.subcommand().unwrap();
    if cmd == "test" {
        return test(service, args);
    }
    let file = path(
        args,
        if cmd == "equivalence" {
            "FILE_A"
        } else {
            "FILE"
        },
    );
    let session = open(service, file)?;
    let mut fields = json!({"session":session});
    if matches!(cmd, "truth-table" | "equivalence") {
        if let Some(strategy) = args.get_one::<String>("strategy") {
            fields["strategy"] = json!(strategy);
        }
        if let Some(corners) = args.get_one::<bool>("four-state-corners") {
            fields["four_state_corners"] = (*corners).into();
        }
        fields["plan_only"] = args.get_flag("plan-only").into();
    }
    let (tool, structured, numbers): (_, &[_], &[_]) = match cmd {
        "inspect" => {
            service.call(Request::SimulationOpen {
                capture: None,
                options: Default::default(),
                session: session.clone(),
                circuit: circuit(args, "circuit"),
            })?;
            if let Some(ticks) = args.get_one::<u64>("ticks").filter(|&&n| n > 0) {
                service.call(Request::from_arguments(
                    "simulation_run",
                    json!({"session":session,"ticks":ticks,"stop_on_breakpoint":false}),
                )?)?;
            }
            if let Some(target) = args.get_one::<String>("trigger-reset-pulse") {
                service.call(Request::from_arguments(
                    "simulation_trigger_reset_pulse",
                    json!({"session":session,"target":io::json_option(target)?}),
                )?)?;
            }
            ("simulation_state", &["path"], &[])
        }
        "run" => {
            if args.get_flag("ignore-breakpoints") {
                fields["stop_on_breakpoint"] = false.into();
            }
            service.call(Request::SimulationOpen {
                capture: None,
                options: Default::default(),
                session,
                circuit: circuit(args, "circuit"),
            })?;
            if let Some(required) = args.get_one::<bool>("require-match") {
                fields["require_match"] = json!(required);
            }
            if let Some(scope) = args.get_one::<String>("state-scope") {
                fields["state_scope"] = json!(scope);
            }
            fields["include_state"] = args.get_flag("include-state").into();
            (
                "simulation_run",
                &["watch", "until", "vcd", "observe", "path", "capture"],
                &["ticks", "sample-every", "trace-window"],
            )
        }
        "truth-table" => {
            if let Some(rows) = args.get_one::<String>("rows") {
                fields["rows"] = json!(rows);
            }
            if let Some(sel) = circuit(args, "circuit") {
                fields["circuit"] = sel;
            }
            (
                "simulation_truth_table",
                &["fixed-inputs", "vectors", "issues"],
                &["max-rows", "max-evaluated"],
            )
        }
        "equivalence" => {
            if let Some(mode) = args.get_one::<String>("match") {
                fields["match"] = json!(mode);
            }
            for key in ["circuit-a", "circuit-b"] {
                if let Some(sel) = circuit(args, key) {
                    fields[key.replace('-', "_")] = sel;
                }
            }
            if let Some(other) = args.get_one::<PathBuf>("FILE_B") {
                fields["other_path"] = other
                    .to_str()
                    .ok_or_else(|| Error::invalid("Expected a UTF-8 project path."))?
                    .into();
            }
            (
                "circuit_equivalence",
                &["fixed-inputs", "pin-map", "vectors"],
                &["samples", "seed", "max-counterexamples", "max-evaluated"],
            )
        }
        _ => unreachable!(),
    };
    for &key in structured {
        if let Some(value) = args.get_one::<String>(key) {
            fields[key.replace('-', "_")] = io::json_option(value)?;
        }
    }
    for &key in numbers {
        if let Some(value) = args.get_one::<u64>(key) {
            fields[key.replace('-', "_")] = (*value).into();
        }
    }
    service.call(Request::from_arguments(tool, fields)?)
}

fn respond(out: &mut impl Write, result: Result<Value>) -> std::io::Result<bool> {
    let success = result.as_ref().is_ok_and(|v| v["passed"] != false);
    io::write(out, &wire_envelope(result))?;
    Ok(success)
}

fn run() -> std::io::Result<bool> {
    let mut out = std::io::stdout().lock();
    // Match the desktop's standalone packaging probe before opening a service.
    if std::env::args_os().skip(1).eq(["--print-plugin-runtime"]) {
        io::write(
            &mut out,
            &json!({
                "abi": slew_core::plugin::api::ABI_VERSION,
                "private_disk_cache": cfg!(target_os = "linux"),
            }),
        )?;
        return Ok(true);
    }
    let matches = match cli_app::app().try_get_matches() {
        Ok(matches) => matches,
        Err(e)
            if matches!(
                e.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            ) =>
        {
            write!(out, "{e}")?;
            return Ok(e.kind() == ErrorKind::DisplayHelp);
        }
        Err(e) => return respond(&mut out, Err(Error::invalid(e))),
    };
    let mut service = match host(&matches) {
        Ok(service) => service,
        Err(e) => return respond(&mut out, Err(e)),
    };
    let (cmd, args) = matches.subcommand().unwrap();
    let result = match cmd {
        "serve" => {
            let jobs = *args.get_one::<u32>("jobs").unwrap();
            cli::run(
                service,
                jobs as usize,
                BufReader::new(std::io::stdin()),
                out,
            )?;
            return Ok(true);
        }
        "run" => script::run(
            service,
            &path(args, "SCRIPT"),
            args.get_one::<PathBuf>("python").map(|p| p.as_os_str()),
            Duration::from_secs(*args.get_one::<u64>("timeout").unwrap()),
            &args
                .get_many::<OsString>("ARGS")
                .into_iter()
                .flatten()
                .cloned()
                .collect::<Vec<_>>(),
        ),
        "python" => {
            let (cmd, args) = args.subcommand().unwrap();
            let force = args.get_flag("force");
            let index;
            let (source, filename) = match cmd {
                "init" => {
                    return respond(&mut out, python::init(&service, &path(args, "DIR"), force));
                }
                "sdk" => (python::SDK, "slew.py"),
                "stubs" => (python::STUBS, "slew.pyi"),
                "api-index" => {
                    index = python::api_index();
                    (index.as_str(), "slew-api-index.md")
                }
                _ => unreachable!(),
            };
            let Some(output) = args.get_one::<PathBuf>("output") else {
                out.write_all(source.as_bytes())?;
                out.flush()?;
                return Ok(true);
            };
            python::write(&service, output, filename, source, force)
        }
        "library" => match args.subcommand().unwrap() {
            (name @ ("repo" | "remote" | "pull" | "sync"), args) => {
                match registry_cli::run(&mut service, name, args) {
                    Ok(report) if !args.get_flag("json") => {
                        out.write_all(report.text.as_bytes())?;
                        return Ok(true);
                    }
                    result => result.map(|report| report.data),
                }
            }
            _ => library(&mut service, args),
        },
        "bundle" => bundle(&mut service, args),
        "inspect" => inspect(&mut service, args),
        "sim" => sim(&mut service, args),
        "render" => render(&mut service, args),
        "convert" => convert(&mut service, args),
        "config" => config(&mut service, args),
        _ => unreachable!(),
    };
    respond(&mut out, result)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod startup_tests;
