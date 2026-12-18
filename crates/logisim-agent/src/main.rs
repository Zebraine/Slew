use logisim_agent::{Error, Patch, ProjectOp, Request, Result, Service, envelope, io};
use logisim_agent::{mcp, schema};
use std::{ffi::OsString, path::Path, process::ExitCode};

fn simulation_tool(command: &std::ffi::OsStr) -> Result<&'static str> {
    Ok(match command.to_str() {
        Some("open") => "simulation_open",
        Some("checkpoint") => "simulation_checkpoint",
        Some("restore") => "simulation_restore",
        Some("fork") => "simulation_fork",
        Some("state") => "simulation_state",
        Some("test") => "simulation_test",
        Some("batch") => "simulation_batch",
        Some("truth-table") => "simulation_truth_table",
        Some("equivalence") => "circuit_equivalence",
        Some("run") => "simulation_run",
        Some("memory-read") => "simulation_memory_read",
        Some("memory-write") => "simulation_memory_write",
        Some("set-input") => "simulation_set_input",
        Some("plugin-action") => "simulation_plugin_action",
        Some("settle") => "simulation_settle",
        Some("step") => "simulation_step",
        Some("tick") => "simulation_tick",
        Some("reset") => "simulation_reset",
        Some("enable") => "simulation_set_enabled",
        _ => return Err(Error::invalid("Unknown simulation command.")),
    })
}

fn circuit_selector(word: &str) -> serde_json::Value {
    word.parse::<u64>().map_or_else(|_| word.into(), Into::into)
}

fn spec_file(service: &Service, file: &Path) -> Result<serde_json::Map<String, serde_json::Value>> {
    let bytes = io::read(&service.resolve_path(file)?)?;
    let serde_json::Value::Object(spec) =
        io::parse_json(&bytes).map_err(|e| Error::new("invalid_json", e))?
    else {
        return Err(Error::invalid("Expected a test spec object."));
    };
    if spec.contains_key("session") {
        return Err(Error::invalid("Supply the session separately."));
    }
    Ok(spec)
}

fn jobs(word: &std::ffi::OsStr) -> Result<usize> {
    word.to_str()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| (1..=64).contains(n))
        .ok_or_else(|| Error::invalid("--jobs requires an integer from 1 to 64."))
}

fn standalone(service: &mut Service, args: &[OsString]) -> Result<serde_json::Value> {
    let (mut file, mut workers) = (None, None);
    for pair in args[1..].chunks(2) {
        match pair {
            [key, value] if key == "--spec" && file.is_none() => file = Some(Path::new(value)),
            [key, value] if key == "--jobs" && workers.is_none() => workers = Some(jobs(value)?),
            _ => return Err(Error::invalid("Use test --spec FILE.json [--jobs N].")),
        }
    }
    let mut spec = spec_file(
        service,
        file.ok_or_else(|| Error::invalid("Missing --spec."))?,
    )?;
    let tool = if spec.contains_key("cases") {
        if let Some(n) = workers {
            spec.insert("jobs".into(), n.into());
        }
        "simulation_batch"
    } else {
        "simulation_test"
    };
    let path = spec
        .remove("path")
        .and_then(|v| v.as_str().map(std::path::PathBuf::from))
        .ok_or_else(|| Error::invalid("Standalone tests require the project path."))?;
    let opened = service.call(Request::ProjectOpen { path })?;
    spec.insert("session".into(), opened["session_id"].clone());
    service.call(Request::from_json(
        serde_json::json!({"tool":tool,"arguments":spec}),
    )?)
}

fn simulation_request(
    service: &Service,
    command: &std::ffi::OsStr,
    options: &[OsString],
) -> Result<Request> {
    let tool = simulation_tool(command)?;
    let mut arguments = serde_json::Map::new();
    let mut has_spec = false;
    let (mut workers, mut fail_fast) = (None, false);
    let mut words = options.iter();
    while let Some(option) = words.next() {
        let key = option
            .to_str()
            .and_then(|s| s.strip_prefix("--"))
            .ok_or_else(|| Error::invalid("Expected a named simulation option."))?;
        if tool == "simulation_batch" {
            match key {
                "jobs" if workers.is_none() => {
                    workers = Some(jobs(
                        words
                            .next()
                            .ok_or_else(|| Error::invalid("Missing --jobs value."))?,
                    )?);
                    continue;
                }
                "fail-fast" if !fail_fast => {
                    fail_fast = true;
                    continue;
                }
                "cases" if has_spec => return Err(Error::invalid("Choose --spec or --cases.")),
                _ => {}
            }
        }
        let field = match key {
            "agent-id" => "agent_id",
            "auto-settle" => "auto_settle",
            "hex-path" => "hex_path",
            "include-state" => "include_state",
            "sample-every" => "sample_every",
            "circuit-a" => "circuit_a",
            "circuit-b" => "circuit_b",
            "fixed-inputs" => "fixed_inputs",
            "four-state-corners" => "four_state_corners",
            "other-path" => "other_path",
            _ => key,
        };
        if arguments.contains_key(field) {
            return Err(Error::invalid(format!("Duplicate --{key}.")));
        }
        let value = if matches!(key, "unknown" | "include-state" | "clear") {
            true.into()
        } else {
            let word = words
                .next()
                .and_then(|w| w.to_str())
                .filter(|s| {
                    key == "argument"
                        || (key == "label" && tool == "simulation_checkpoint")
                        || (!s.is_empty() && !s.starts_with("--"))
                })
                .ok_or_else(|| Error::invalid(format!("Missing value for --{key}.")))?;
            match key {
                "id" | "value" | "ticks" | "limit" | "samples" | "seed" | "sample-every"
                | "address" | "count" => word.parse::<u64>().map_err(Error::invalid)?.into(),
                "spec"
                    if matches!(tool, "simulation_test" | "simulation_batch")
                        && !has_spec
                        && !arguments.contains_key("cases") =>
                {
                    has_spec = true;
                    let spec = spec_file(service, Path::new(word))?;
                    for (key, value) in spec {
                        if arguments.insert(key.clone(), value).is_some() {
                            return Err(Error::invalid(format!("Duplicate {key}.")));
                        }
                    }
                    continue;
                }
                "steps" | "setup" | "cases" | "fixed-inputs" | "vectors" => io::json_option(word)?,
                "circuit" | "circuit-a" | "circuit-b" => circuit_selector(word),
                "reset" | "auto-settle" | "enabled" | "four-state-corners" => {
                    word.parse::<bool>().map_err(Error::invalid)?.into()
                }
                "watch" | "until" | "path" | "words" | "vcd" => io::json_option(word)?,
                "fill" if !word.starts_with("0x") && !word.starts_with("0b") => {
                    word.parse::<u32>().map_err(Error::invalid)?.into()
                }
                "session" | "checkpoint" | "mode" | "agent-id" | "action" | "argument"
                | "label" | "hex-path" | "fill" | "other-path" => word.into(),
                _ => return Err(Error::invalid(format!("Unknown --{key}."))),
            }
        };
        arguments.insert(field.into(), value);
    }
    if let Some(n) = workers {
        arguments.insert("jobs".into(), n.into());
    }
    if fail_fast {
        arguments.insert("fail_fast".into(), true.into());
    }
    Request::from_json(serde_json::json!({"tool":tool, "arguments":arguments}))
}

fn parse(args: &[OsString], service: &Service) -> Result<Request> {
    let [group, command, options @ ..] = args else {
        return Err(Error::invalid("Expected a group and command."));
    };
    if group == "simulation" {
        return simulation_request(service, command, options);
    }
    let mut flags = std::collections::BTreeMap::new();
    let mut mode = None;
    let mut no_backup = false;
    let mut iter = options.iter();
    while let Some(flag) = iter.next() {
        match flag.to_str() {
            Some(s @ ("--dry-run" | "--apply")) if mode.is_none() => mode = Some(s == "--dry-run"),
            Some("--no-backup") if !no_backup => no_backup = true,
            Some(
                s @ ("--output"
                | "--expected-output-sha256"
                | "--circuit"
                | "--config"
                | "--wasm"
                | "--path"
                | "--main"
                | "--id-seed"
                | "--ops"
                | "--session"
                | "--expected-sha256"),
            ) if !flags.contains_key(s) => {
                let value = iter
                    .next()
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| Error::invalid(format!("Missing value for {s}.")))?;
                flags.insert(s, value);
            }
            _ => return Err(Error::invalid("Unknown or duplicate option.")),
        }
    }
    let mut take = |name| {
        flags
            .remove(name)
            .ok_or_else(|| Error::invalid(format!("Missing {name}.")))
    };
    let req = match (group.to_str(), command.to_str()) {
        (Some("settings"), Some("catalog")) => Request::SettingsCatalog {},
        (Some("settings"), Some("get")) => Request::SettingsGet {
            config: take("--config")?.into(),
        },
        (Some("settings"), Some("patch")) => {
            let config = service.resolve_path(Path::new(take("--config")?))?;
            let path = service.resolve_path(Path::new(take("--ops")?))?;
            let dry_run = mode
                .take()
                .ok_or_else(|| Error::invalid("Specify --dry-run or --apply."))?;
            let patch = Patch::from_bytes(&io::read(&path)?)?;
            Request::SettingsPatch {
                config,
                dry_run,
                ops: patch.ops,
                expected_sha256: patch.expected_sha256,
            }
        }
        (Some("plugin"), Some("catalog")) => Request::PluginCatalog {
            path: take("--wasm")?.into(),
        },
        (Some("project"), Some("catalog")) => Request::ProjectCatalog {},
        (Some("project"), Some("create")) => {
            let path = take("--path")?.into();
            let mut text = |key: &str| {
                flags
                    .remove(key)
                    .map(|s| {
                        s.to_str()
                            .map(str::to_owned)
                            .ok_or_else(|| Error::invalid(format!("Invalid UTF-8 for {key}.")))
                    })
                    .transpose()
            };
            Request::ProjectCreate {
                path,
                main: text("--main")?,
                id_seed: text("--id-seed")?,
            }
        }
        (Some("project"), Some("open")) => Request::ProjectOpen {
            path: take("--path")?.into(),
        },
        (Some(group), Some(action)) => {
            let session = take("--session")?
                .to_str()
                .ok_or_else(|| Error::invalid("Invalid session ID."))?
                .to_owned();
            match (group, action) {
                ("project", "patch") => {
                    let path = service.resolve_path(Path::new(take("--ops")?))?;
                    let dry_run = mode
                        .take()
                        .ok_or_else(|| Error::invalid("Specify --dry-run or --apply."))?;
                    let edits = Patch::<ProjectOp>::from_bytes(&io::read(&path)?)?;
                    Request::ProjectPatch {
                        session,
                        dry_run,
                        expected_sha256: edits.expected_sha256,
                        ops: edits.ops,
                    }
                }
                ("project", "convert") => {
                    let output = take("--output")?.into();
                    let expected_output_sha256 = flags
                        .remove("--expected-output-sha256")
                        .map(|s| {
                            s.to_str()
                                .map(str::to_owned)
                                .ok_or_else(|| Error::invalid("Invalid output SHA-256."))
                        })
                        .transpose()?;
                    Request::ProjectConvert {
                        session,
                        output,
                        expected_output_sha256,
                        backup: !std::mem::take(&mut no_backup),
                    }
                }
                ("project", "save") => {
                    let expected_sha256 = flags
                        .remove("--expected-sha256")
                        .map(|v| {
                            v.to_str()
                                .map(str::to_owned)
                                .ok_or_else(|| Error::invalid("Invalid SHA-256."))
                        })
                        .transpose()?;
                    Request::ProjectSave {
                        session,
                        expected_sha256,
                        backup: !std::mem::take(&mut no_backup),
                    }
                }
                ("project", "netlist" | "metrics" | "check") => {
                    let circuit = flags
                        .remove("--circuit")
                        .map(|value| {
                            value
                                .to_str()
                                .map(circuit_selector)
                                .ok_or_else(|| Error::invalid("Invalid circuit."))
                        })
                        .transpose()?;
                    if action == "metrics" {
                        Request::ProjectMetrics { session, circuit }
                    } else if action == "netlist" {
                        Request::ProjectNetlist { session, circuit }
                    } else {
                        Request::ProjectCheck { session, circuit }
                    }
                }
                ("project", "snapshot") => Request::ProjectSnapshot { session },
                ("project", "close") => Request::ProjectClose { session },
                _ => return Err(Error::invalid("Unknown command.")),
            }
        }
        _ => return Err(Error::invalid("Invalid command.")),
    };
    if !flags.is_empty() || mode.is_some() || no_backup {
        return Err(Error::invalid("Unexpected option for this command."));
    }
    Ok(req)
}

fn startup(mut args: &[OsString]) -> Result<(Service, &[OsString])> {
    let (mut root, mut cache, mut limit) = (None, None, None);
    while let Some(flag) = args.first() {
        let option = match flag.to_str() {
            Some("--memory-limit-mib") if limit.is_none() => {
                let [_, value, rest @ ..] = args else {
                    return Err(Error::invalid("Missing memory limit."));
                };
                limit = Some(
                    value
                        .to_str()
                        .unwrap_or_default()
                        .parse::<usize>()
                        .map_err(Error::invalid)?,
                );
                args = rest;
                continue;
            }
            Some("--memory-limit-mib") => return Err(Error::invalid("Duplicate memory limit.")),
            Some("--root") => &mut root,
            Some("--wasm-cache") => &mut cache,
            _ => break,
        };
        let [_, directory, rest @ ..] = args else {
            return Err(Error::invalid(
                "Expected a directory for the startup option.",
            ));
        };
        if directory.is_empty() || option.replace(Path::new(directory)).is_some() {
            return Err(Error::invalid("Empty or duplicate startup option."));
        }
        args = rest;
    }
    let mut service = root
        .map(Service::with_root)
        .transpose()?
        .unwrap_or_default();
    if let Some(path) = cache {
        service = service.with_wasm_cache(path)?;
    }
    if let Some(mib) = limit {
        service = service.with_memory_limit_mib(mib)?;
    }
    Ok((service, args))
}

fn help(args: &[OsString]) -> Result<serde_json::Value> {
    let mut data = mcp::tool_list();
    let commands = schema::commands();
    if args.len() > 1 && !matches!(args[0].to_str(), Some("sdk" | "schema" | "script")) {
        let group = args[0].to_str().unwrap_or_default();
        let selected = match args {
            [_, command, _] if group == "simulation" => Some(simulation_tool(command)?.to_owned()),
            [_, command, _] => Some(format!("{group}_{}", command.to_string_lossy())),
            _ if group == "test" => None,
            _ => None,
        };
        data["tools"]
            .as_array_mut()
            .expect("tool catalog")
            .retain(|tool| {
                let name = tool["name"].as_str().expect("tool name");
                if group == "test" {
                    return matches!(name, "simulation_test" | "simulation_batch");
                }
                selected.as_ref().map_or_else(
                    || {
                        name.starts_with(group)
                            || (group == "simulation" && name == "circuit_equivalence")
                    },
                    |key| name == key,
                )
            });
    }
    if data["tools"].as_array().unwrap().is_empty() {
        return Err(Error::invalid("Unknown command."));
    }
    data["test"] = commands["test"].clone();
    data["usage"] = format!("logisim-agent [--root DIR] [--wasm-cache DIR] [--memory-limit-mib N] {} | GROUP COMMAND [OPTIONS]",commands.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" | ")).into();
    data["commands"] = commands;
    data["memory_limit_mib"]="Host-only budget for estimated resident bytes across all workers, 1 to 16384 MiB (default 512).".into();
    data["jobs"]="Choose 1 to 64. The CLI defaults to one command at a time and emits replies in line order. Batches default to available parallelism, capped at 64 and the case count.".into();
    data["wasm_cache"] = "Optional Linux private Wasmtime cache. Use an absolute directory without '..', independent of --root. Omit for RAM only.".into();
    data["project"] = data["commands"]["project"].clone();
    data["simulation"] = concat!(
        "simulation open|checkpoint|restore|fork|state|set-input|plugin-action|settle|step|tick|run|test|batch|truth-table|equivalence|memory-read|memory-write|reset|enable --session ID. ",
        "Use checkpoint [--label TEXT], restore --checkpoint ID or fork [--checkpoint ID] with --session ID. ",
        "Use simulation test --session ID --spec FILE.json or --steps JSON. ",
        "Use simulation batch --session ID (--spec FILE.json | --cases JSON) [--jobs N] [--fail-fast]. ",
        "Use simulation truth-table --session ID [--circuit SEL] [--fixed-inputs JSON] [--vectors JSON] [--limit N]. ",
        "Use simulation equivalence --session ID [--circuit-a SEL] [--circuit-b SEL] [--other-path FILE] [--fixed-inputs JSON] [--samples N] [--seed N] [--four-state-corners true|false]. ",
        "Use --circuit ID_OR_NAME when opening. Use --id N, --agent-id TEXT or --label TEXT. Pass --path, --watch, --until, --vcd and --words as JSON. ",
        "Use --ticks N, --sample-every N, --include-state, --address N, --count N, --fill N, --clear or --hex-path FILE as applicable."
    ).into();
    Ok(data)
}

fn parse_line(service: &Service, value: serde_json::Value) -> Result<Request> {
    if value.is_array() {
        let words: Vec<String> = serde_json::from_value(value).map_err(Error::invalid)?;
        let args: Vec<_> = words.into_iter().map(OsString::from).collect();
        parse(&args, service)
    } else {
        Request::from_json(value)
    }
}

fn run() -> std::io::Result<bool> {
    let words: Vec<_> = std::env::args_os().skip(1).collect();
    let mut out = std::io::stdout().lock();
    let (mut service, args) = match startup(&words) {
        Ok(startup) => startup,
        Err(e) => {
            io::write(&mut out, &envelope(Err(e)))?;
            return Ok(false);
        }
    };
    if args == [OsString::from("--help")]
        || matches!(args, [group, flag] if matches!(group.to_str(), Some("sdk"|"schema"|"script")) && flag == "--help")
        || matches!(args, [group, cmd, flag] if ((group=="sdk" && cmd=="python") || (group=="script" && cmd=="run")) && flag=="--help")
        || matches!(args, [group, .., flag] if (group == "simulation" || group=="project" || (group=="test" && args.len()==2)) && flag == "--help" && args.len() <= 3)
    {
        let help = help(args);
        let ok = help.is_ok();
        io::write(&mut out, &envelope(help))?;
        return Ok(ok);
    }
    if args == [OsString::from("mcp")] {
        mcp::run(service, std::io::BufReader::new(std::io::stdin()), out)?;
        return Ok(true);
    }
    if let [group, rest @ ..] = args
        && group == "script"
    {
        let result = logisim_agent::script::run(service, rest);
        let ok = result.is_ok();
        io::write(&mut out, &envelope(result))?;
        return Ok(ok);
    }
    if matches!(
        args.first().and_then(|arg| arg.to_str()),
        Some("schema" | "sdk")
    ) {
        use std::io::Write;
        let result = match schema::export(&service, args) {
            Ok(schema::Export::Text(source)) => {
                out.write_all(source.as_bytes())?;
                out.flush()?;
                return Ok(true);
            }
            Ok(schema::Export::Data(data)) => Ok(data),
            Err(error) => Err(error),
        };
        let ok = result.is_ok();
        io::write(&mut out, &envelope(result))?;
        return Ok(ok);
    }
    if args.first().is_some_and(|group| group == "test") {
        let result = standalone(&mut service, args);
        let ok = result.as_ref().is_ok_and(|v| v["passed"] == true);
        io::write(&mut out, &envelope(result))?;
        return Ok(ok);
    }
    if args.first().is_some_and(|group| group == "lrs") {
        let result = match args {
            [_, cmd, i, input] if cmd == "inspect" && i == "--input" => {
                service.inspect_lrs(Path::new(input), None)
            }
            [_, cmd, i, input, o, output] if i == "--input" && o == "--output" => {
                match cmd.to_str() {
                    Some("migrate") => service.migrate_lrs(Path::new(input), Path::new(output)),
                    Some("inspect") => {
                        service.inspect_lrs(Path::new(input), Some(Path::new(output)))
                    }
                    _ => Err(Error::invalid("Expected lrs migrate or inspect.")),
                }
            }
            _ => Err(Error::invalid(
                "Use lrs migrate --input OLD --output NEW or lrs inspect --input FILE [--output JSON].",
            )),
        };
        let ok = result.is_ok();
        io::write(&mut out, &envelope(result))?;
        return Ok(ok);
    }
    if args.first().is_some_and(|arg| arg == "cli") {
        let workers = match args {
            [_] => Ok(1),
            [_, flag, n] if flag == "--jobs" => jobs(n),
            _ => Err(Error::invalid("Use cli [--jobs N].")),
        };
        match workers {
            Err(e) => {
                io::write(&mut out, &envelope(Err(e)))?;
                return Ok(false);
            }
            Ok(1) => {}
            Ok(n) => {
                logisim_agent::cli::run(
                    service,
                    n,
                    std::io::BufReader::new(std::io::stdin()),
                    out,
                    parse_line,
                )?;
                return Ok(true);
            }
        }
    } else {
        let req = parse(args, &service);
        let stays_open = matches!(
            req,
            Ok(Request::ProjectOpen { .. } | Request::ProjectCreate { .. })
        );
        let result = req.and_then(|r| service.call(r));
        let ok = result.is_ok();
        io::write(&mut out, &envelope(result))?;
        if !stays_open || !ok {
            return Ok(ok);
        }
    }
    io::lines(std::io::stdin().lock(), |line| {
        let result = line
            .and_then(|value| parse_line(&service, value))
            .and_then(|r| service.call(r));
        io::write(&mut out, &envelope(result))
    })?;
    Ok(true)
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
