//! Release comparison on known, validated documents. All candidate byte buffers
//! decoded here are produced in memory by the corresponding serializer.
use super::binary::plugin_field;
use super::component::{MemoryData, PartKind, PlaData, PositionalProperties};
use super::*;
use serde_json::{Value, json};
use slew_core::plugin::api;
use std::hint::black_box;
use std::time::Instant;

fn measure<T>(mut operation: impl FnMut() -> T, runs: usize) -> Value {
    for _ in 0..3 {
        black_box(operation());
    }
    let mut ns = Vec::with_capacity(runs);
    for _ in 0..runs {
        let start = Instant::now();
        let value = black_box(operation());
        ns.push(start.elapsed().as_nanos() as u64);
        drop(value);
    }
    ns.sort_unstable();
    json!({"p50_us": ns[(runs*50).div_ceil(100)-1] as f64/1000.,
           "p95_us": ns[(runs*95).div_ceil(100)-1] as f64/1000.})
}

fn compare<T>(
    p: &Project,
    runs: usize,
    header: usize,
    make: impl Fn(&Project) -> T,
    encode: impl Fn(&T) -> Vec<u8>,
    decode: impl Fn(&[u8]) -> T,
    open: impl Fn(T) -> Result<Project>,
) -> Result<Value> {
    let t = make(p);
    let bytes = encode(&t);
    let restored = open(decode(&bytes))?;
    if Native::encode(p)? != Native::encode(&restored)? || bytes != encode(&make(&restored)) {
        return Err(Error(
            "Candidate round trip changed the document or bytes".into(),
        ));
    }
    Ok(
        json!({"bytes":bytes.len()+header,"dto_parse":measure(||decode(&bytes),runs),
        "dto_write":measure(||encode(&t),runs),
        "open":measure(||open(decode(&bytes)).unwrap(),runs),
        "save":measure(||encode(&make(p)),runs)}),
    )
}

/// Compare codec and model costs independently. `runs` is the sample count per phase.
pub fn report(p: &Project, runs: usize) -> Result<Value> {
    if !(1..=10000).contains(&runs) {
        return Err(Error("Expected 1..10000 samples".into()));
    }
    if p.has_v4_primitives() || p.has_frames() || p.uses_v2_features() {
        return Err(Error(
            "Legacy JSON and Postcard comparisons require a v1 project".into(),
        ));
    }
    let make = |p: &Project| Native::encode(p).unwrap();
    Native::encode(p)?;
    let mut json = compare(
        p,
        runs,
        0,
        make,
        |n| serde_json::to_vec(n).unwrap(),
        |b| serde_json::from_slice(b).unwrap(),
        Native::decode,
    )?;
    let mut cbor = compare(
        p,
        runs,
        6,
        make,
        |n| {
            let mut out = limits::Output::default();
            cbor::encode(&mut out, n).unwrap();
            out.bytes
        },
        |b| cbor::decode(b).unwrap(),
        Native::decode,
    )?;
    let postcard = compare(
        p,
        runs,
        6,
        |p| PositionalDocument::from(make(p)),
        |n| postcard::to_allocvec(n).unwrap(),
        |b| postcard::from_bytes::<PositionalDocument>(b).unwrap(),
        |n| Native::from(n).decode(),
    )?;
    let compact = serde_json::to_vec(&make(p)).unwrap();
    let binary = super::serialize_native(p)?;
    assert_eq!(cbor["bytes"], binary.len());
    json["checked_parse"] = measure(
        || {
            limits::check(&compact).unwrap();
            serde_json::from_slice::<Native>(&compact).unwrap()
        },
        runs,
    );
    cbor["checked_parse"] = measure(|| super::cbor::document(&binary).unwrap(), runs);
    json["checked_open"] = measure(|| super::parse_legacy_json(&compact).unwrap(), runs);
    cbor["checked_open"] = measure(|| super::parse_native(&binary).unwrap(), runs);
    json["checked_save"] = measure(
        || {
            let mut out = limits::Output::default();
            serde_json::to_writer(&mut out, &make(p)).unwrap();
            limits::check(&out.bytes).unwrap();
            out.bytes
        },
        runs,
    );
    cbor["checked_save"] = measure(|| super::serialize_native(p).unwrap(), runs);
    Ok(json!({"compact_json":json,"cbor":cbor,"postcard":postcard}))
}

#[derive(Serialize, Deserialize)]
struct PositionalPart {
    agent_id: String,
    kind: PartKind,
    position: Point,
    properties: PositionalProperties,
    #[serde(with = "plugin_field")]
    plugin: Option<api::Component>,
    memory: Option<MemoryData>,
    pla: Option<PlaData>,
}
macro_rules! convert_part {
    ($from:ty => $to:ty) => {
        impl From<$from> for $to {
            fn from(p: $from) -> Self {
                Self {
                    agent_id: p.agent_id,
                    kind: p.kind,
                    position: p.position,
                    properties: p.properties.into(),
                    plugin: p.plugin,
                    memory: p.memory,
                    pla: p.pla,
                }
            }
        }
    };
}
convert_part!(Part => PositionalPart);
convert_part!(PositionalPart => Part);

// Postcard cannot skip the absent library fields. Keep its original v1 layout.
#[derive(Serialize, Deserialize)]
struct PositionalDocument {
    format: String,
    version: u16,
    main: String,
    circuits: Vec<PositionalDefinition>,
    plugin_sources: Vec<PluginSource>,
}
#[derive(Serialize, Deserialize)]
struct PositionalDefinition {
    display_order: usize,
    agent_id: String,
    name: String,
    label: CircuitLabel,
    appearance: Option<Package>,
    components: Vec<PositionalPart>,
    wires: Vec<Segment>,
}
impl From<Native> for PositionalDocument {
    fn from(n: Native) -> Self {
        Self {
            format: n.format,
            version: n.version,
            main: n.main,
            plugin_sources: n.plugin_sources,
            circuits: n
                .circuits
                .into_iter()
                .map(|d| PositionalDefinition {
                    display_order: d.display_order,
                    agent_id: d.agent_id,
                    name: d.name,
                    label: d.label,
                    appearance: d.appearance,
                    wires: d.wires,
                    components: d.components.into_iter().map(Into::into).collect(),
                })
                .collect(),
        }
    }
}
impl From<PositionalDocument> for Native {
    fn from(n: PositionalDocument) -> Self {
        Self {
            format: n.format,
            version: n.version,
            main: n.main,
            plugin_sources: n.plugin_sources,
            circuit_libraries: None,
            circuits: n
                .circuits
                .into_iter()
                .map(|d| Definition {
                    display_order: d.display_order,
                    agent_id: d.agent_id,
                    name: d.name,
                    label: d.label,
                    appearance: d.appearance,
                    wires: d.wires,
                    visibility: None,
                    library_origin: None,
                    components: d.components.into_iter().map(Into::into).collect(),
                })
                .collect(),
        }
    }
}
