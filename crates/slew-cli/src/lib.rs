//! Local CLI protocol. A service owns its sessions for the lifetime of one transport.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

mod bundles;
pub use bundles::{BundleImport, DependencyMode};
pub mod cli;
mod libraries;
pub use libraries::LibraryKind;
mod digest;
mod errors;
pub mod io;
mod memory;
mod native;
mod paths;
mod plugins;
pub mod policy;
mod protocol;
pub use protocol::decode_suite;
mod project;
pub mod python;
mod render;
pub mod script;
mod settings;
mod simulation;
use project::Session;
pub use project::{
    Guard,
    inspection::{
        LabelMode, MetricsLabels, MetricsOptions, MetricsQuery, NetSelection, NetSort, TextScope,
    },
    patch::ProjectOp,
    reference::Reference,
    scope::{NeighborhoodQuery, NetlistQuery, SnapshotDetail, SnapshotQuery},
};
use simulation::{
    control::{Action, Input},
    memory::{MemoryRead, MemoryWrite},
    observe::Options,
    run::Run,
    target::Identity,
};

pub const PROTOCOL: u8 = 2;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CheckScope {
    #[default]
    Definition,
    Hierarchy,
}

/// The spelling used only when deriving seeded IDs for built-in placements.
/// Snapshot-based generators historically hashed display names.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SeedDirectionCase {
    #[default]
    Lowercase,
    Display,
}

#[derive(Clone, Debug, Serialize)]
pub struct Error {
    pub code: &'static str,
    #[serde(serialize_with = "serialize_details")]
    pub details: Value,
    pub message: String,
}

// Keep the actionable local evidence ahead of the bounded trial history.
// The default JSON object serializer would alphabetize "attempts" first.
fn serialize_details<S: serde::Serializer>(
    details: &Value,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    if let Some(map) = details.as_object()
        && map.contains_key("blocker_summary")
    {
        let first = ["blocker_summary", "stub"];
        return serializer.collect_map(
            first
                .iter()
                .filter_map(|k| map.get_key_value(*k))
                .chain(map.iter().filter(|(key, _)| !first.contains(&key.as_str()))),
        );
    }
    details.serialize(serializer)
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
    serde_json::to_value(wire_envelope(result)).expect("JSON envelope")
}

/// Serialize directly to preserve diagnostic order on all protocol transports.
pub fn wire_envelope(result: Result<Value>) -> impl Serialize {
    #[derive(Serialize)]
    #[serde(untagged)]
    enum Envelope {
        Success {
            data: Value,
            ok: bool,
            protocol: u8,
        },
        Failure {
            error: Error,
            ok: bool,
            protocol: u8,
        },
    }
    match result {
        Ok(data) => Envelope::Success {
            data,
            ok: true,
            protocol: PROTOCOL,
        },
        Err(error) => Envelope::Failure {
            error,
            ok: false,
            protocol: PROTOCOL,
        },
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
#[serde(rename_all = "snake_case", deny_unknown_fields)]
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
    ComponentCatalog {
        #[serde(default, deserialize_with = "supplied")]
        wasm: Option<PathBuf>,
        #[serde(default, deserialize_with = "supplied")]
        kind: Option<String>,
        #[serde(default)]
        compact: bool,
    },
    ComponentGeometry(project::geometry::GeometryRequest),
    GeometryVariants(project::geometry::Variants),
    LibraryCatalog {
        session: Option<String>,
        kind: Option<LibraryKind>,
    },
    ProjectLibraryAdd {
        session: String,
        path: PathBuf,
        #[serde(default)]
        circuits: Vec<String>,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        guard: Guard,
    },
    ProjectLibraryCheckUpdates {
        session: String,
        library_id: Option<String>,
    },
    ProjectLibraryUpdate {
        session: String,
        library_id: String,
        #[serde(default)]
        allow_breaking: bool,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        guard: Guard,
    },
    ProjectLibraryDetach {
        session: String,
        circuit: Value,
        #[serde(default)]
        dry_run: bool,
        #[serde(default)]
        guard: Guard,
    },
    ProjectExportBundle {
        session: String,
        output: PathBuf,
        #[serde(default)]
        include_library_sources: bool,
        #[serde(default)]
        force: bool,
    },
    BundleInspect {
        path: PathBuf,
    },
    BundleImport(BundleImport),
    PluginCatalog {
        path: PathBuf,
    },
    ProjectCreate {
        path: PathBuf,
        #[serde(default, deserialize_with = "supplied")]
        main: Option<String>,
        #[serde(default, deserialize_with = "supplied")]
        id_seed: Option<String>,
        #[serde(default)]
        seed_direction_case: SeedDirectionCase,
    },
    ProjectOpen {
        path: PathBuf,
    },
    ProjectRender(render::Render),
    ProjectCheckpoint {
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        label: Option<String>,
    },
    ProjectCheckpoints {
        session: String,
    },
    ProjectRestore {
        session: String,
        checkpoint_id: String,
        #[serde(default)]
        guard: Guard,
    },
    ProjectNetlist {
        #[serde(flatten)]
        query: NetlistQuery,
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
    },
    ProjectMetrics {
        #[serde(flatten)]
        query: MetricsQuery,
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
    },
    ProjectCheck {
        session: String,
        #[serde(default)]
        scope: CheckScope,
        #[serde(default, deserialize_with = "supplied")]
        detail: Option<String>,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
    },
    ProjectSnapshot {
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
        #[serde(flatten)]
        query: SnapshotQuery,
    },
    ProjectPlan {
        session: String,
        #[serde(default)]
        guard: Guard,
        #[serde(default)]
        inspect: Vec<String>,
        #[serde(default, deserialize_with = "supplied")]
        metrics_options: Option<MetricsOptions>,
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
        #[serde(default)]
        guard: Guard,
        #[serde(default = "backup_enabled")]
        backup: bool,
    },
    ProjectConvert {
        session: String,
        output: PathBuf,
        #[serde(default)]
        guard: Guard,
        #[serde(default = "backup_enabled")]
        backup: bool,
    },
    ProjectClose {
        session: String,
    },
    SimulationOpen {
        #[serde(default, deserialize_with = "supplied")]
        capture: Option<simulation::capture::Config>,
        #[serde(flatten)]
        options: Options,
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        circuit: Option<Value>,
    },
    SimulationCheckpoint {
        #[serde(default)]
        report: bool,
        session: String,
        #[serde(default, deserialize_with = "supplied")]
        label: Option<String>,
    },
    SimulationRestore {
        #[serde(default)]
        report: bool,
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
        #[serde(flatten)]
        options: Options,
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
    SimulationTriggerResetPulse {
        #[serde(flatten)]
        options: Options,
        session: String,
        target: Value,
    },
    SimulationPluginAction {
        #[serde(flatten)]
        options: Options,
        session: String,
        id: Option<slew_core::Id>,
        agent_id: Option<String>,
        action: String,
        #[serde(default)]
        argument: String,
    },
    SimulationSetInput {
        #[serde(flatten)]
        options: Options,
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
        options: Options,
        #[serde(default)]
        path: Vec<Value>,
        session: String,
    },
    SimulationStep {
        #[serde(flatten)]
        options: Options,
        #[serde(default)]
        path: Vec<Value>,
        session: String,
    },
    SimulationTick {
        #[serde(flatten)]
        options: Options,
        session: String,
    },
    SimulationReset {
        #[serde(flatten)]
        options: Options,
        session: String,
    },
    SimulationSetEnabled {
        #[serde(flatten)]
        options: Options,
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

impl Request {
    fn session(&self) -> Option<&str> {
        match self {
            Self::LibraryCatalog { session, .. } => session.as_deref(),
            Self::ProjectLibraryAdd { session, .. }
            | Self::ProjectLibraryCheckUpdates { session, .. }
            | Self::ProjectLibraryUpdate { session, .. }
            | Self::ProjectLibraryDetach { session, .. }
            | Self::ProjectExportBundle { session, .. } => Some(session),
            Self::BundleInspect { .. } | Self::BundleImport(_) => None,
            Self::ComponentGeometry(request) => request.session(),
            Self::GeometryVariants(request) => request.component.session(),
            Self::SimulationTruthTable(request) => Some(&request.session),
            Self::CircuitEquivalence(request) => Some(&request.session),
            Self::SimulationBatch(batch) => Some(&batch.session),
            Self::ProjectRender(request) => Some(&request.session),
            Self::ProjectNetlist { session, .. }
            | Self::ProjectCheckpoint { session, .. }
            | Self::ProjectCheckpoints { session }
            | Self::ProjectRestore { session, .. }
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
            | Self::SimulationTriggerResetPulse { session, .. }
            | Self::SimulationPluginAction { session, .. }
            | Self::SimulationSetInput { session, .. }
            | Self::SimulationSettle { session, .. }
            | Self::SimulationStep { session, .. }
            | Self::SimulationTick { session, .. }
            | Self::SimulationReset { session, .. }
            | Self::SimulationSetEnabled { session, .. } => Some(session),
            Self::ProjectCreate { .. }
            | Self::ProjectOpen { .. }
            | Self::SettingsCatalog {}
            | Self::SettingsGet { .. }
            | Self::SettingsPatch { .. }
            | Self::ComponentCatalog { .. }
            | Self::PluginCatalog { .. } => None,
        }
    }
}

const MAX_SESSIONS: usize = 64;

pub struct Service {
    cache: std::sync::Arc<project::Cache>,
    wasm: crate::plugins::Host,
    root: Option<paths::Root>,
    sessions: HashMap<String, Session>,
}
impl Default for Service {
    fn default() -> Self {
        Self {
            cache: project::Cache::new(memory::DEFAULT_LIMIT),
            wasm: Default::default(),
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
            wasm: self.wasm.clone(),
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
        self.wasm.cache = Some(path.to_owned());
        Ok(self)
    }

    /// Opt in at startup. Protocol clients cannot redirect the host's search paths.
    pub fn with_library_config(mut self, config: &Path) -> Result<Self> {
        let path = self
            .resolve_path(config)?
            .canonicalize()
            .map_err(io::file_error)?;
        let file: slew_preferences::schema::File =
            serde_json::from_slice(&io::read(&path)?).map_err(Error::invalid)?;
        file.validate_local().map_err(Error::invalid)?;
        let dir = path.parent().expect("absolute configuration file");
        self.wasm.paths.user_dir = Some(dir.join("libraries"));
        self.wasm.paths.extra_dirs = file
            .libraries
            .unwrap_or_default()
            .directories
            .into_iter()
            .map(|p| dir.join(p))
            .collect();
        self.wasm.paths.legacy_fallback_dir = file.plugins.and_then(|p| {
            p.fallback_directory
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| dir.join(s))
        });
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
            Request::ProjectOpen { path } => {
                Session::open(&self.resolve_path(&path)?, self.wasm.clone(), &self.cache)?
            }
            Request::ProjectCreate {
                path,
                main,
                id_seed,
                seed_direction_case,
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
                    seed_direction_case,
                    self.wasm.clone(),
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

    fn progress(
        &mut self,
        session: &str,
        action: Action,
        path: &[Value],
        options: Options,
    ) -> Result<Value> {
        let (project, runtime) = self.runtime(session)?;
        runtime.admitted(|rt| rt.progress(project, session, action, path, options))
    }
    pub fn call(&mut self, request: Request) -> Result<Value> {
        match request {
            Request::ComponentGeometry(request) => request.measure(self),
            Request::GeometryVariants(request) => request.measure(self),
            Request::LibraryCatalog { session, kind } => {
                self.library_catalog(session.as_deref(), kind)
            }
            Request::ProjectLibraryAdd {
                session,
                path,
                circuits,
                dry_run,
                guard,
            } => {
                let doc = self
                    .sessions
                    .get_mut(&session)
                    .ok_or_else(unknown_session)?;
                doc.add_library(
                    &session,
                    &path,
                    &circuits,
                    dry_run,
                    &guard,
                    self.root.as_ref(),
                )
            }
            Request::ProjectLibraryCheckUpdates {
                session,
                library_id,
            } => {
                let paths = self.search_paths(Some(&session))?;
                self.sessions[&session].check_library_updates(
                    &session,
                    library_id.as_deref(),
                    &paths,
                )
            }
            Request::ProjectLibraryUpdate {
                session,
                library_id,
                allow_breaking,
                dry_run,
                guard,
            } => {
                let paths = self.search_paths(Some(&session))?;
                self.sessions
                    .get_mut(&session)
                    .ok_or_else(unknown_session)?
                    .update_library(
                        &session,
                        &library_id,
                        allow_breaking,
                        dry_run,
                        &guard,
                        (&paths, self.root.as_ref()),
                    )
            }
            Request::ProjectLibraryDetach {
                session,
                circuit,
                dry_run,
                guard,
            } => self
                .sessions
                .get_mut(&session)
                .ok_or_else(unknown_session)?
                .detach_library(&session, &circuit, dry_run, &guard),
            Request::BundleInspect { path } => self.inspect_bundle(&path),
            Request::BundleImport(request) => self.import_bundle(request),
            Request::ProjectExportBundle {
                session,
                output,
                include_library_sources,
                force,
            } => self.export_bundle(&session, &output, include_library_sources, force),
            Request::PluginCatalog { path } => {
                plugins::catalog(&self.resolve_path(&path)?, self.wasm.cache.as_deref())
            }
            Request::ComponentCatalog {
                kind,
                compact,
                wasm,
            } => {
                if let Some(path) = wasm {
                    if kind.is_some() || compact {
                        return Err(Error::invalid("Use wasm without kind or compact."));
                    }
                    plugins::catalog(&self.resolve_path(&path)?, self.wasm.cache.as_deref())
                } else {
                    project::catalog::catalog(kind.as_deref(), compact)
                }
            }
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
                guard,
                inspect,
                metrics_options,
                mut prefix_ops,
                op,
            } => {
                prefix_ops.push(*op);
                self.sessions
                    .get(&session)
                    .ok_or_else(project::patch::missing_session)?
                    .plan(
                        &session,
                        project::patch::Options::plan(guard, inspect, metrics_options),
                        &prefix_ops,
                        self.root.as_ref(),
                        &self.cache.fonts,
                    )
            }
            Request::ProjectPatch {
                session,
                options,
                ops,
            } => self
                .sessions
                .get_mut(&session)
                .ok_or_else(project::patch::missing_session)?
                .patch(
                    &session,
                    options,
                    &ops,
                    self.root.as_ref(),
                    &self.cache.fonts,
                ),
            Request::ProjectConvert {
                session,
                output,
                guard,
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
                doc.convert(&session, &path, format, &guard, backup)
            }
            Request::ProjectSave {
                session,
                guard,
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
                doc.save(&session, &guard, backup)
            }
            Request::ProjectClose { session } => {
                self.sessions.remove(&session).ok_or_else(unknown_session)?;
                Ok(json!({"session_id":session,"closed":true}))
            }
            Request::ProjectRender(request) => request.execute(self),
            Request::ProjectCheckpoint { session, label } => self
                .sessions
                .get_mut(&session)
                .ok_or_else(unknown_session)?
                .project_checkpoint(&session, label),
            Request::ProjectCheckpoints { session } => Ok(self
                .sessions
                .get(&session)
                .ok_or_else(unknown_session)?
                .project_checkpoints(&session)),
            Request::ProjectRestore {
                session,
                checkpoint_id,
                guard,
            } => self
                .sessions
                .get_mut(&session)
                .ok_or_else(unknown_session)?
                .project_restore(&session, &checkpoint_id, &guard),
            Request::ProjectNetlist {
                session,
                circuit,
                query,
            } => self
                .sessions
                .get(&session)
                .ok_or_else(unknown_session)?
                .inspecting()
                .netlist(circuit.as_ref(), &query),
            Request::ProjectMetrics {
                session,
                circuit,
                query,
            } => self
                .sessions
                .get(&session)
                .ok_or_else(unknown_session)?
                .inspecting()
                .metrics(circuit.as_ref(), query, &self.cache.fonts),
            Request::ProjectCheck {
                session,
                circuit,
                detail,
                scope,
            } => self
                .sessions
                .get(&session)
                .ok_or_else(unknown_session)?
                .inspecting()
                .check(circuit.as_ref(), detail.as_deref(), scope),
            Request::ProjectSnapshot {
                session,
                circuit,
                query,
            } => self
                .sessions
                .get(&session)
                .ok_or_else(unknown_session)?
                .snapshot(&session, circuit.as_ref(), &query),
            Request::SimulationOpen {
                capture,
                session,
                circuit,
                options,
            } => {
                options.validate_command()?;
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
                    let mut runtime =
                        simulation::Runtime::open_template(template, memory::Category::Runtimes)?;
                    runtime.configure_capture(capture, None)?;
                    doc.clear_checkpoints();
                    doc.simulation = Some(runtime);
                } else if let Some(runtime) = &mut doc.simulation {
                    runtime.configure_capture(capture, None)?;
                }
                let runtime = doc.simulation.as_ref().expect("opened above");
                let mut state = runtime.observe(&doc.project, &session, None, None, &options)?;
                state["opened"] = true.into();
                state["created"] = created.into();
                Ok(state)
            }
            Request::SimulationCheckpoint {
                session,
                label,
                report,
            } => self
                .sessions
                .get_mut(&session)
                .ok_or_else(unknown_session)?
                .checkpoint(&session, label, report),
            Request::SimulationRestore {
                report,
                session,
                checkpoint,
            } => self
                .sessions
                .get_mut(&session)
                .ok_or_else(unknown_session)?
                .restore(&session, &checkpoint, report),
            Request::SimulationFork {
                session,
                checkpoint,
            } => {
                let id = new_session_id(&self.sessions)?;
                let seed = self.fork_seed(&session, checkpoint)?;
                self.open_fork(id, seed)
            }
            Request::SimulationTriggerResetPulse {
                session,
                target,
                options,
            } => {
                let (identity, path) = simulation::target::component_target(&target)?;
                self.progress(
                    &session,
                    Action::TriggerResetPulse(identity),
                    &path,
                    options,
                )
            }
            Request::SimulationPluginAction {
                options,
                session,
                id,
                agent_id,
                action,
                argument,
            } => {
                let target = project::reference::Reference::from_ids(id, agent_id)
                    .map_err(Error::invalid)?;
                self.progress(
                    &session,
                    Action::Plugin {
                        target,
                        action,
                        argument,
                    },
                    &[],
                    options,
                )
            }
            Request::SimulationSetInput {
                options,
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
                self.progress(&session, Action::SetInput(target, input), &[], options)
            }
            Request::SimulationSettle {
                session,
                path,
                options,
            } => self.progress(&session, Action::Settle, &path, options),
            Request::SimulationStep {
                session,
                path,
                options,
            } => self.progress(&session, Action::Step, &path, options),
            Request::SimulationTick { options, session } => {
                self.progress(&session, Action::Tick, &[], options)
            }
            Request::SimulationReset { options, session } => {
                self.progress(&session, Action::Reset, &[], options)
            }
            Request::SimulationSetEnabled {
                options,
                session,
                enabled,
            } => self.progress(&session, Action::SetEnabled(enabled), &[], options),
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
                options,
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
                    &options,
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
