//! Local CLI protocol. A service owns its sessions for the lifetime of one transport.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub mod cli;
mod digest;
mod errors;
pub mod io;
mod memory;
mod native;
mod paths;
mod plugins;
pub mod policy;
mod project;
pub mod python;
mod render;
pub mod script;
mod settings;
mod simulation;
use project::Session;
pub use project::patch::ProjectOp;
use simulation::{
    control::{Action, Input},
    memory::{MemoryRead, MemoryWrite},
    run::Run,
    target::Identity,
};

pub const PROTOCOL: u8 = 1;
#[derive(Clone, Debug, Serialize)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
    pub details: Value,
}
impl Error {
    pub fn new(code: &'static str, message: impl ToString) -> Self {
        debug_assert!(
            errors::CODES.iter().any(|(name, _)| *name == code),
            "Unregistered CLI error {code}"
        );
        Self {
            code,
            message: message.to_string(),
            details: json!({}),
        }
    }
    pub fn invalid(message: impl ToString) -> Self {
        Self::new("invalid_arguments", message)
    }
}
pub type Result<T> = std::result::Result<T, Error>;

pub fn envelope(result: Result<Value>) -> Value {
    match result {
        Ok(data) => {
            let mut result = json!({"ok":true,"protocol":PROTOCOL});
            result["data"] = data;
            result
        }
        Err(error) => json!({"ok":false,"protocol":PROTOCOL,"error":error}),
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub key: String,
    pub value: Value,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch<T = Operation> {
    pub expected_sha256: Option<String>,
    pub ops: Vec<T>,
}
#[derive(Debug, Deserialize)]
#[serde(
    tag = "tool",
    content = "arguments",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Request {
    SettingsCatalog {},
    SettingsGet {
        config: PathBuf,
    },
    SettingsPatch {
        config: PathBuf,
        dry_run: bool,
        expected_sha256: Option<String>,
        ops: Vec<Operation>,
    },
    #[serde(alias = "component_catalog")]
    ProjectCatalog {},
    ComponentGeometry(project::geometry::GeometryRequest),
    PluginCatalog {
        path: PathBuf,
    },
    ProjectCreate {
        path: PathBuf,
        #[serde(default, deserialize_with = "supplied")]
        main: Option<String>,
        #[serde(default, deserialize_with = "supplied")]
        id_seed: Option<String>,
    },
    ProjectOpen {
        path: PathBuf,
    },
    ProjectRender(render::Render),
    ProjectNetlist {
        #[serde(default)]
        include_wires: bool,
        #[serde(default)]
        include_bits: bool,
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
    },
    ProjectMetrics {
        labels: Option<String>,
        nets: Option<String>,
        sort: Option<String>,
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
    },
    ProjectCheck {
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        detail: Option<String>,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
    },
    ProjectSnapshot {
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
        #[serde(default, deserialize_with = "supplied")]
        fields: Option<Vec<String>>,
    },
    ProjectPlan {
        session: String,
        #[serde(default)]
        prefix_ops: Vec<ProjectOp>,
        op: Box<ProjectOp>,
    },
    ProjectPatch {
        session: String,
        #[serde(flatten)]
        options: project::patch::Options,
        ops: Vec<ProjectOp>,
    },
    ProjectSave {
        session: String,
        expected_sha256: Option<String>,
        #[serde(default = "backup_enabled")]
        backup: bool,
    },
    ProjectConvert {
        session: String,
        output: PathBuf,
        expected_output_sha256: Option<String>,
        #[serde(default = "backup_enabled")]
        backup: bool,
    },
    ProjectClose {
        session: String,
    },
    SimulationOpen {
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
    },
    SimulationCheckpoint {
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        label: Option<String>,
    },
    SimulationRestore {
        session: String,
        checkpoint: String,
    },
    SimulationFork {
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        checkpoint: Option<String>,
    },
    SimulationExplain {
        session: String,
        target: Value,
        #[serde(flatten)]
        options: simulation::explain::Options,
    },
    SimulationState {
        #[serde(default, deserialize_with = "supplied")]
        observe: Option<simulation::observe::Observation>,
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        path: Option<Vec<Value>>,
        #[serde(default, deserialize_with = "supplied")]
        watch: Option<Vec<Value>>,
    },
    SimulationTruthTable(simulation::combinational::TruthTable),
    CircuitEquivalence(simulation::combinational::Equivalence),
    SimulationRun(Run),
    SimulationBatch(Box<simulation::batch::Batch>),
    SimulationTest {
        session: String,
        #[serde(flatten)]
        spec: Box<simulation::testbench::Spec>,
    },
    SimulationMemoryRead(MemoryRead),
    SimulationMemoryWrite(MemoryWrite),
    SimulationPluginAction {
        session: String,
        id: Option<slew_core::Id>,
        agent_id: Option<String>,
        action: String,
        #[serde(default)]
        argument: String,
    },
    SimulationSetInput {
        session: String,
        #[serde(flatten)]
        target: Identity,
        #[serde(default, deserialize_with = "supplied")]
        value: Option<u32>,
        #[serde(default, deserialize_with = "supplied")]
        unknown: Option<bool>,
    },
    SimulationSettle {
        #[serde(flatten)]
        options: simulation::observe::Options,
        session: String,
    },
    SimulationStep {
        #[serde(flatten)]
        options: simulation::observe::Options,
        session: String,
    },
    SimulationTick {
        session: String,
    },
    SimulationReset {
        session: String,
    },
    SimulationSetEnabled {
        session: String,
        enabled: bool,
    },
}

// Missing optional arguments and explicit JSON null have different meanings in the protocol.
fn supplied<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

// Serde structs also accept positional arrays. Protocol v1 uses named objects so
// a write always has an explicit mode and every edit identifies its key.
fn check_arguments(arguments: &Value) -> Result<()> {
    if !arguments.is_object() {
        return Err(Error::invalid(
            "Expected a JSON object with named arguments.",
        ));
    }
    if let Some(ops) = arguments.get("ops").and_then(Value::as_array) {
        for (index, op) in ops.iter().enumerate() {
            if !op.is_object() {
                return Err(project::patch::indexed(
                    Error::invalid("Each operation must be a named JSON object."),
                    index,
                ));
            }
            if op["op"] == "layout_circuit"
                && op["pinned"]
                    .as_array()
                    .is_some_and(|items| items.iter().any(|item| !item.is_object()))
            {
                return Err(project::patch::indexed(
                    Error::invalid("Use named component references for pinned."),
                    index,
                ));
            }
            if matches!(op["op"].as_str(), Some("route_nets" | "auto_partition")) {
                let policy = &op["policy"];
                if op.get("policy").is_some_and(|v| !v.is_object())
                    || ["routing", "subcircuits"]
                        .iter()
                        .any(|key| policy.get(key).is_some_and(|v| !v.is_object()))
                    || ["nets", "groups"].iter().any(|key| {
                        op[key]
                            .as_array()
                            .is_some_and(|items| items.iter().any(|item| !item.is_object()))
                    })
                {
                    return Err(project::patch::indexed(
                        Error::invalid("Use named objects for policies, nets and groups."),
                        index,
                    ));
                }
            }
        }
    }
    Ok(())
}

fn decode_error<T: serde::de::DeserializeOwned>(value: &Value, err: serde_json::Error) -> Error {
    if let Some(ops) = value["ops"].as_array() {
        for (i, op) in ops.iter().enumerate() {
            if let Err(e) = T::deserialize(op) {
                return project::patch::indexed(Error::invalid(e), i);
            }
        }
    }
    Error::invalid(err)
}
impl<T: serde::de::DeserializeOwned> Patch<T> {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let value = serde_json::from_slice(bytes).map_err(|e| Error::new("invalid_json", e))?;
        check_arguments(&value)?;
        // Decode the original object to retain serde's duplicate-field checks.
        serde_json::from_slice(bytes).map_err(|e| decode_error::<T>(&value, e))
    }
}
impl Request {
    fn session(&self) -> Option<&str> {
        match self {
            Self::ComponentGeometry(request) => request.session(),
            Self::SimulationTruthTable(request) => Some(&request.session),
            Self::CircuitEquivalence(request) => Some(&request.session),
            Self::SimulationBatch(batch) => Some(&batch.session),
            Self::ProjectRender(request) => Some(&request.session),
            Self::ProjectNetlist { session, .. }
            | Self::ProjectMetrics { session, .. }
            | Self::ProjectCheck { session, .. }
            | Self::ProjectSnapshot { session, .. }
            | Self::ProjectPlan { session, .. }
            | Self::ProjectPatch { session, .. }
            | Self::ProjectConvert { session, .. }
            | Self::ProjectSave { session, .. }
            | Self::ProjectClose { session }
            | Self::SimulationOpen { session, .. }
            | Self::SimulationCheckpoint { session, .. }
            | Self::SimulationRestore { session, .. }
            | Self::SimulationFork { session, .. }
            | Self::SimulationExplain { session, .. }
            | Self::SimulationState { session, .. }
            | Self::SimulationTest { session, .. }
            | Self::SimulationRun(Run { session, .. })
            | Self::SimulationMemoryRead(MemoryRead { session, .. })
            | Self::SimulationMemoryWrite(MemoryWrite { session, .. })
            | Self::SimulationPluginAction { session, .. }
            | Self::SimulationSetInput { session, .. }
            | Self::SimulationSettle { session, .. }
            | Self::SimulationStep { session, .. }
            | Self::SimulationTick { session }
            | Self::SimulationReset { session }
            | Self::SimulationSetEnabled { session, .. } => Some(session),
            Self::ProjectCreate { .. }
            | Self::ProjectOpen { .. }
            | Self::SettingsCatalog {}
            | Self::SettingsGet { .. }
            | Self::SettingsPatch { .. }
            | Self::ProjectCatalog {}
            | Self::PluginCatalog { .. } => None,
        }
    }

    pub fn from_json(value: Value) -> Result<Self> {
        if value["tool"] == "project_plan" {
            let mut ops = value["arguments"]["prefix_ops"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            ops.push(value["arguments"]["op"].clone());
            let args = json!({"ops":ops});
            check_arguments(&args)?;
            return Self::deserialize(&value).map_err(|e| decode_error::<ProjectOp>(&args, e));
        }
        check_arguments(&value["arguments"])?;
        Self::deserialize(&value).map_err(|e| {
            if value["tool"] == "project_patch" {
                decode_error::<ProjectOp>(&value["arguments"], e)
            } else {
                Error::invalid(e)
            }
        })
    }
}

const MAX_SESSIONS: usize = 64;

pub struct Service {
    cache: std::sync::Arc<project::Cache>,
    wasm_cache: Option<PathBuf>,
    root: Option<paths::Root>,
    sessions: HashMap<String, Session>,
}
impl Default for Service {
    fn default() -> Self {
        Self {
            cache: project::Cache::new(memory::DEFAULT_LIMIT),
            wasm_cache: None,
            root: None,
            sessions: HashMap::new(),
        }
    }
}
impl Service {
    fn peer(&self) -> Self {
        Self {
            cache: self.cache.clone(),
            root: self.root.clone(),
            wasm_cache: self.wasm_cache.clone(),
            sessions: HashMap::new(),
        }
    }

    /// Host policy. Set before dispatching any requests.
    pub fn with_memory_limit_mib(mut self, mib: usize) -> Result<Self> {
        let bytes = mib
            .checked_mul(memory::MIB)
            .filter(|_| (1..=16384).contains(&mib))
            .ok_or_else(|| Error::invalid("--memory-limit-mib requires 1 to 16384 MiB."))?;
        if !self.sessions.is_empty() {
            return Err(Error::invalid("Set the memory limit at startup."));
        }
        self.cache = project::Cache::new(bytes);
        Ok(self)
    }

    pub fn with_root(directory: &Path) -> Result<Self> {
        Ok(Self {
            root: Some(paths::Root::new(directory)?),
            ..Self::default()
        })
    }

    /// Host policy only. Tool requests cannot select or change the cache directory.
    pub fn with_wasm_cache(mut self, path: &Path) -> Result<Self> {
        if !path.is_absolute()
            || path.parent().is_none()
            || path
                .components()
                .any(|part| part == std::path::Component::ParentDir)
        {
            return Err(Error::invalid(
                "--wasm-cache requires an absolute directory without '..'.",
            ));
        }
        self.wasm_cache = Some(path.to_owned());
        Ok(self)
    }

    /// Check a caller-supplied path, including CLI patch files read before dispatch.
    pub fn resolve_path(&self, path: &Path) -> Result<PathBuf> {
        match &self.root {
            Some(root) => root.resolve(path),
            None => Ok(path.to_owned()),
        }
    }

    fn open_session(&mut self, id: String, request: Request) -> Result<Value> {
        let session = match request {
            Request::ProjectOpen { path } => Session::open(
                &self.resolve_path(&path)?,
                self.wasm_cache.clone(),
                &self.cache,
            )?,
            Request::ProjectCreate {
                path,
                main,
                id_seed,
            } => {
                if slew_file::ProjectFormat::from_extension(&path)
                    != Some(slew_file::ProjectFormat::Lrs)
                {
                    return Err(Error::invalid("Choose a .lrs project path."));
                }
                Session::create(
                    &self.resolve_path(&path)?,
                    main,
                    id_seed,
                    self.wasm_cache.clone(),
                    &self.cache,
                )?
            }
            _ => unreachable!("only open and create start a project session"),
        };
        let data = session.summary(&id);
        self.sessions.insert(id, session);
        Ok(data)
    }

    fn runtime(
        &mut self,
        session: &str,
    ) -> Result<(&slew_core::Project, &mut simulation::Runtime)> {
        let doc = self.sessions.get_mut(session).ok_or_else(unknown_session)?;
        Ok((
            &doc.project,
            doc.simulation.as_mut().ok_or_else(simulation_not_open)?,
        ))
    }

    fn control(&mut self, session: &str, action: Action) -> Result<Value> {
        let (project, runtime) = self.runtime(session)?;
        runtime.admitted(|rt| rt.control(project, session, action))
    }
    fn progress(
        &mut self,
        session: &str,
        action: Action,
        options: simulation::observe::Options,
    ) -> Result<Value> {
        let (project, runtime) = self.runtime(session)?;
        runtime.admitted(|rt| rt.progress(project, session, action, options))
    }
    pub fn call(&mut self, request: Request) -> Result<Value> {
        match request {
            Request::ComponentGeometry(request) => request.measure(self),
            Request::PluginCatalog { path } => {
                plugins::catalog(&self.resolve_path(&path)?, self.wasm_cache.as_deref())
            }
            Request::ProjectCatalog {} => Ok(project::catalog::catalog()),
            Request::SettingsCatalog {} => Ok(settings::catalog()),
            Request::SettingsGet { config } => settings::get(&self.resolve_path(&config)?),
            Request::SettingsPatch {
                config,
                expected_sha256,
                ops,
                dry_run,
            } => {
                let config = self.resolve_path(&config)?;
                if !dry_run && let Some(root) = &self.root {
                    root.check_sidecars(&config, false)?;
                }
                settings::patch(&config, expected_sha256.as_deref(), ops, dry_run)
            }
            Request::ProjectOpen { .. } | Request::ProjectCreate { .. } => {
                let id = new_session_id(&self.sessions)?;
                self.open_session(id, request)
            }
            Request::ProjectPlan {
                session,
                mut prefix_ops,
                op,
            } => {
                prefix_ops.push(*op);
                self.sessions
                    .get(&session)
                    .ok_or_else(unknown_session)?
                    .plan(&session, &prefix_ops, self.root.as_ref())
            }
            Request::ProjectPatch {
                session,
                options,
                ops,
            } => self
                .sessions
                .get_mut(&session)
                .ok_or_else(unknown_session)?
                .patch(&session, options, &ops, self.root.as_ref()),
            Request::ProjectConvert {
                session,
                output,
                expected_output_sha256,
                backup,
            } => {
                let format = slew_file::ProjectFormat::from_extension(&output)
                    .ok_or_else(|| Error::invalid("Choose a .lrs or .circ destination."))?;
                let path = self.resolve_path(&output)?;
                let doc = self.sessions.get(&session).ok_or_else(unknown_session)?;
                if let Some(root) = &self.root {
                    root.resolve(&doc.path)?;
                    root.check_sidecars(&path, backup)?;
                }
                doc.convert(
                    &session,
                    &path,
                    format,
                    expected_output_sha256.as_deref(),
                    backup,
                )
            }
            Request::ProjectSave {
                session,
                expected_sha256,
                backup,
            } => {
                let doc = self
                    .sessions
                    .get_mut(&session)
                    .ok_or_else(unknown_session)?;
                if let Some(root) = &self.root {
                    root.resolve(&doc.path)?;
                    root.check_sidecars(&doc.path, backup)?;
                }
                doc.save(&session, expected_sha256.as_deref(), backup)
            }
            Request::ProjectClose { session } => {
                self.sessions.remove(&session).ok_or_else(unknown_session)?;
                Ok(json!({"session_id":session,"closed":true}))
            }
            Request::ProjectRender(request) => request.execute(self),
            Request::ProjectNetlist {
                session,
                circuit,
                include_wires,
                include_bits,
            } => self
                .sessions
                .get(&session)
                .ok_or_else(unknown_session)?
                .inspecting()
                .netlist(circuit.as_ref(), include_wires, include_bits),
            Request::ProjectMetrics {
                session,
                circuit,
                labels,
                nets,
                sort,
            } => self
                .sessions
                .get(&session)
                .ok_or_else(unknown_session)?
                .inspecting()
                .metrics(
                    circuit.as_ref(),
                    labels.as_deref(),
                    nets.as_deref(),
                    sort.as_deref(),
                ),
            Request::ProjectCheck {
                session,
                circuit,
                detail,
            } => self
                .sessions
                .get(&session)
                .ok_or_else(unknown_session)?
                .inspecting()
                .check(circuit.as_ref(), detail.as_deref()),
            Request::ProjectSnapshot {
                session,
                circuit,
                fields,
            } => self
                .sessions
                .get(&session)
                .ok_or_else(unknown_session)?
                .snapshot(&session, circuit.as_ref(), fields.as_deref()),
            Request::SimulationOpen { session, circuit } => {
                let doc = self
                    .sessions
                    .get_mut(&session)
                    .ok_or_else(unknown_session)?;
                let active = doc.simulation.as_ref().map(simulation::Runtime::root);
                let root = circuit
                    .as_ref()
                    .map(|v| doc.circuit_id(v))
                    .transpose()?
                    .or(active)
                    .unwrap_or(doc.project.main);
                let created = active != Some(root);
                if created {
                    let template =
                        simulation::Template::prepare(&self.cache, doc, &doc.project, root)?;
                    let runtime =
                        simulation::Runtime::open_template(template, memory::Category::Runtimes)?;
                    doc.clear_checkpoints();
                    doc.simulation = Some(runtime);
                }
                let runtime = doc.simulation.as_ref().expect("opened above");
                let mut state = runtime.state(&doc.project, &session);
                state["opened"] = true.into();
                state["created"] = created.into();
                Ok(state)
            }
            Request::SimulationCheckpoint { session, label } => self
                .sessions
                .get_mut(&session)
                .ok_or_else(unknown_session)?
                .checkpoint(&session, label),
            Request::SimulationRestore {
                session,
                checkpoint,
            } => self
                .sessions
                .get_mut(&session)
                .ok_or_else(unknown_session)?
                .restore(&session, &checkpoint),
            Request::SimulationFork {
                session,
                checkpoint,
            } => {
                let id = new_session_id(&self.sessions)?;
                let seed = self.fork_seed(&session, checkpoint)?;
                self.open_fork(id, seed)
            }
            Request::SimulationPluginAction {
                session,
                id,
                agent_id,
                action,
                argument,
            } => {
                let target = project::reference::Reference::from_ids(id, agent_id)
                    .map_err(Error::invalid)?;
                self.control(
                    &session,
                    Action::Plugin {
                        target,
                        action,
                        argument,
                    },
                )
            }
            Request::SimulationSetInput {
                session,
                target,
                value,
                unknown,
            } => {
                let input = match (value, unknown) {
                    (Some(n), None) => Input::Known(n),
                    (None, Some(true)) => Input::Unknown,
                    _ => {
                        return Err(Error::invalid(
                            "Specify exactly one of value or unknown:true.",
                        ));
                    }
                };
                self.control(&session, Action::SetInput(target, input))
            }
            Request::SimulationSettle { session, options } => {
                self.progress(&session, Action::Settle, options)
            }
            Request::SimulationStep { session, options } => {
                self.progress(&session, Action::Step, options)
            }
            Request::SimulationTick { session } => self.control(&session, Action::Tick),
            Request::SimulationReset { session } => self.control(&session, Action::Reset),
            Request::SimulationSetEnabled { session, enabled } => {
                self.control(&session, Action::SetEnabled(enabled))
            }
            Request::SimulationExplain {
                session,
                target,
                options,
            } => {
                let query = simulation::explain::Query { target, options };
                let (project, runtime) = self.runtime(&session)?;
                let mut report = query.execute(runtime, project)?;
                report["session_id"] = session.into();
                Ok(report)
            }
            Request::SimulationState {
                observe,
                session,
                path,
                watch,
            } => {
                let (project, runtime) = self.runtime(&session)?;
                runtime.observe(
                    project,
                    &session,
                    path.as_deref(),
                    watch.as_deref(),
                    observe.as_ref(),
                )
            }
            Request::SimulationTruthTable(request) => {
                let doc = self
                    .sessions
                    .get(&request.session)
                    .ok_or_else(unknown_session)?;
                request.execute(self, doc)
            }
            Request::CircuitEquivalence(request) => {
                let doc = self
                    .sessions
                    .get(&request.session)
                    .ok_or_else(unknown_session)?;
                request.execute(self, doc)
            }
            Request::SimulationBatch(batch) => {
                let doc = self
                    .sessions
                    .get(&batch.session)
                    .ok_or_else(unknown_session)?;
                batch.execute(self, doc)
            }
            Request::SimulationTest { session, spec } => {
                let doc = self.sessions.get(&session).ok_or_else(unknown_session)?;
                spec.execute(self, doc, &session)
            }
            Request::SimulationRun(mut request) => {
                if let Some(vcd) = &mut request.vcd {
                    vcd.prepare(self)?;
                }
                let (project, runtime) = self.runtime(&request.session)?;
                runtime.admitted(|rt| rt.run(project, request))
            }
            Request::SimulationMemoryRead(request) => {
                let (project, runtime) = self.runtime(&request.session)?;
                runtime.memory_read(project, request)
            }
            Request::SimulationMemoryWrite(mut request) => {
                if let Some(file) = &mut request.edit.hex_path {
                    *file = self.resolve_path(file)?;
                }
                let (project, runtime) = self.runtime(&request.session)?;
                runtime.admitted(|rt| rt.memory_write(project, request))
            }
        }
    }
}

fn new_session_id<T>(sessions: &HashMap<String, T>) -> Result<String> {
    if sessions.len() >= MAX_SESSIONS {
        return Err(Error::new(
            "session_limit",
            format!(
                "At most {MAX_SESSIONS} project sessions may be open. Close a session before opening another."
            ),
        ));
    }
    loop {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|e| Error::new("unavailable", e))?;
        let id = format!("{:032x}", u128::from_be_bytes(bytes));
        if !sessions.contains_key(&id) {
            return Ok(id);
        }
    }
}

fn backup_enabled() -> bool {
    true
}

fn simulation_not_open() -> Error {
    Error::new(
        "simulation_not_open",
        "Open the simulation for this project session first.",
    )
}
fn unknown_session() -> Error {
    Error::new(
        "unknown_session",
        "Project session is not open in this process.",
    )
}
#[cfg(test)]
mod tests;
