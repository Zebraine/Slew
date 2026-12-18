//! Validated authoring options shared by patch operations and scripts.
use crate::{Error, Result};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::{Value, json};

pub use logisim_core::routing::{RoutePreset as RoutingPreset, TunnelMode as TunnelPolicy};

impl From<&RoutingPolicy> for logisim_core::routing::BatchConfig {
    fn from(p: &RoutingPolicy) -> Self {
        Self {
            preset: p.preset,
            tunnel_policy: p.tunnel_policy,
            max_wire_span: p.max_wire_span,
            max_crossings: p.max_crossings,
            max_fanout_direct: p.max_fanout_direct,
            congestion_passes: p.congestion_passes,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoutingPolicy {
    pub tunnel_policy: TunnelPolicy,
    pub preset: RoutingPreset,
    #[serde(deserialize_with = "max_wire_span")]
    pub max_wire_span: Option<u32>,
    #[serde(deserialize_with = "max_crossings")]
    pub max_crossings: Option<u32>,
    #[serde(deserialize_with = "max_fanout_direct")]
    pub max_fanout_direct: Option<u32>,
    #[serde(deserialize_with = "congestion_passes")]
    pub congestion_passes: u8,
}

impl Default for RoutingPolicy {
    fn default() -> Self {
        Self {
            tunnel_policy: TunnelPolicy::default(),
            preset: RoutingPreset::default(),
            max_wire_span: None,
            max_crossings: None,
            max_fanout_direct: None,
            congestion_passes: 4,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SubcircuitPolicy {
    pub auto_subcircuits: bool,
    #[serde(deserialize_with = "max_components_per_sheet")]
    pub max_components_per_sheet: Option<u32>,
    #[serde(deserialize_with = "max_external_ports")]
    pub max_external_ports: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuthoringPolicy {
    pub routing: RoutingPolicy,
    pub subcircuits: SubcircuitPolicy,
}

// Keep the bounds in one place for deserialization, CLI overrides and exports.
const SPAN: (u32, u32) = (100, 100_000);
const CROSSINGS: (u32, u32) = (0, 500);
const FANOUT: (u32, u32) = (2, 64);
const PASSES: (u32, u32) = (1, 16);
const COMPONENTS: (u32, u32) = (16, 2000);
const PORTS: (u32, u32) = (2, 128);

macro_rules! optional_limit {
    ($name:ident, $range:ident) => {
        fn $name<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<u32>, D::Error> {
            let (min, max) = $range;
            let value = Option::<u32>::deserialize(d);
            match value {
                Ok(None) => Ok(None),
                Ok(Some(n)) if (min..=max).contains(&n) => Ok(Some(n)),
                _ => Err(de::Error::custom(format!(
                    "{} must be null or an integer from {min} to {max}",
                    stringify!($name)
                ))),
            }
        }
    };
}

optional_limit!(max_wire_span, SPAN);
optional_limit!(max_crossings, CROSSINGS);
optional_limit!(max_fanout_direct, FANOUT);
optional_limit!(max_components_per_sheet, COMPONENTS);
optional_limit!(max_external_ports, PORTS);

fn congestion_passes<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<u8, D::Error> {
    let (min, max) = PASSES;
    match u8::deserialize(d) {
        Ok(n) if (min..=max).contains(&u32::from(n)) => Ok(n),
        _ => Err(de::Error::custom(format!(
            "congestion_passes must be an integer from {min} to {max}"
        ))),
    }
}

impl AuthoringPolicy {
    pub fn from_json(value: Value) -> Result<Self> {
        if !value.is_object()
            || ["routing", "subcircuits"]
                .iter()
                .any(|k| value.get(k).is_some_and(|v| !v.is_object()))
        {
            return Err(Error::invalid(
                "Expected an authoring policy object with optional routing and subcircuits objects.",
            ));
        }
        serde_json::from_value(value).map_err(Error::invalid)
    }
}

pub(crate) fn schemas() -> Value {
    use RoutingPreset::*;
    use TunnelPolicy::*;
    let limit = |(min, max): (u32, u32), description: &str| json!({"type":["integer","null"],"minimum":min,"maximum":max,"description":description});
    let object = |mut properties: Value, defaults: Value| {
        for (key, field) in properties.as_object_mut().unwrap() {
            field["default"] = defaults[key].clone();
        }
        json!({"type":"object","additionalProperties":false,"properties":properties,"default":defaults})
    };
    let routing = object(
        json!({
            "tunnel_policy":{"type":"string","enum":[Never,GlobalOnly,Congested,Auto],"description":"When the script may use tunnels."},
            "preset":{"type":"string","enum":[Compact,Balanced,LowCrossing,ZeroTunnel],"description":"Requested routing strategy."},
            "max_wire_span":limit(SPAN,"Maximum wire span in grid units."),
            "max_crossings":limit(CROSSINGS,"Requested crossing budget."),
            "max_fanout_direct":limit(FANOUT,"Fan-out limit for direct wiring."),
            "congestion_passes":{"type":"integer","minimum":PASSES.0,"maximum":PASSES.1,"description":"Requested number of congestion passes."}
        }),
        json!(RoutingPolicy::default()),
    );
    let subcircuits = object(
        json!({
            "auto_subcircuits":{"type":"boolean","description":"Request automatic partitioning."},
            "max_components_per_sheet":limit(COMPONENTS,"Component budget per sheet."),
            "max_external_ports":limit(PORTS,"External port budget per extracted definition.")
        }),
        json!(SubcircuitPolicy::default()),
    );
    json!({
        "RoutingPolicy":routing,
        "SubcircuitPolicy":subcircuits,
        "AuthoringPolicy":object(json!({"routing":routing,"subcircuits":subcircuits}),json!(AuthoringPolicy::default()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_bounds_match_export() {
        let policy = AuthoringPolicy::from_json(json!({})).unwrap();
        assert_eq!(policy.routing.tunnel_policy, TunnelPolicy::Never);
        assert_eq!(policy.routing.preset, RoutingPreset::Balanced);
        assert_eq!(policy.routing.congestion_passes, 4);
        assert!(!policy.subcircuits.auto_subcircuits);
        let schema = &schemas()["AuthoringPolicy"];
        assert_eq!(schema["default"], json!(policy));
        for (section, object) in schema["properties"].as_object().unwrap() {
            for (name, field) in object["properties"].as_object().unwrap() {
                if let (Some(min), Some(max)) =
                    (field["minimum"].as_i64(), field["maximum"].as_i64())
                {
                    for n in [min - 1, min, max, max + 1] {
                        let parsed = AuthoringPolicy::from_json(json!({section:{name:n}}));
                        assert_eq!(parsed.is_ok(), (min..=max).contains(&n), "{name}={n}");
                        if let Err(e) = parsed {
                            assert_eq!(e.code, "invalid_arguments");
                            assert!(e.message.contains(name));
                        }
                    }
                }
            }
        }
        for bad in [
            json!([]),
            json!({"routing":[]}),
            json!({"routing":{"tunnel_policy":"on"}}),
            json!({"subcircuits":{"extra":1}}),
            json!({"unknown":false}),
        ] {
            assert!(AuthoringPolicy::from_json(bad).is_err());
        }
    }
}
