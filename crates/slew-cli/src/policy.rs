//! Validated authoring options shared by patch operations and scripts.
use crate::{Error, Result};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::Value;

pub use slew_core::routing::{
    RoutePreset as RoutingPreset, RouteQuality, TunnelMode as TunnelPolicy,
};

pub type KeepoutRect = [[i32; 2]; 2];

pub(crate) fn valid_keepout(rect: &KeepoutRect) -> bool {
    let [[x, y], [u, v]] = *rect;
    let limit = slew_core::layout::COORD_LIMIT;
    x <= u && y <= v && x >= -limit && y >= -limit && u <= limit && v <= limit
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LabelAvoidance {
    #[default]
    None,
    Estimated,
    Measured,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LabelPolicy {
    #[default]
    Hard,
    Soft,
}

/// Per-operation overrides of the corresponding policy fields.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct Avoidance {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub avoid_labels: Option<LabelAvoidance>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub keepouts: Option<Vec<KeepoutRect>>,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct RouteOptions {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    avoid_labels: Option<LabelAvoidance>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    keepouts: Option<Vec<KeepoutRect>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    label_policy: Option<LabelPolicy>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    quality: Option<RouteQuality>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    forbid_unrelated_label_hits: Option<bool>,
}

impl RouteOptions {
    pub fn resolve(&self, mut policy: RoutingPolicy) -> RoutingPolicy {
        if let Some(quality) = self.quality {
            policy.quality = quality;
        }
        if self.label_policy.is_some() {
            policy.label_policy = self.label_policy;
        }
        if let Some(strict) = self.forbid_unrelated_label_hits {
            policy.forbid_unrelated_label_hits = strict;
        }
        if let Some(mode) = self.avoid_labels {
            policy.avoid_labels = mode;
        }
        if let Some(boxes) = &self.keepouts {
            policy.keepouts.clone_from(boxes);
        }
        policy
    }
}

impl From<&RoutingPolicy> for slew_core::routing::BatchConfig {
    fn from(p: &RoutingPolicy) -> Self {
        Self {
            keepouts: p
                .keepouts
                .iter()
                .map(|&[[x, y], [u, v]]| slew_core::routing::Keepout {
                    min: slew_core::Point::new(x, y),
                    max: slew_core::Point::new(u, v),
                    label: None,
                })
                .collect(),
            quality: p.quality,
            protect_tunnel_captions: p.label_policy == Some(LabelPolicy::Soft)
                || p.forbid_unrelated_label_hits,
            preset: p.preset,
            tunnel_policy: p.tunnel_policy,
            max_wire_span: p.max_wire_span,
            max_crossings: p.max_crossings,
            max_fanout_direct: p.max_fanout_direct,
            congestion_passes: p.congestion_passes,
        }
    }
}

impl RoutingPolicy {
    pub(crate) fn validate(&self, path: &str) -> Result<()> {
        let error = |key: &str, message: &str| {
            let mut e = Error::new("invalid_edit", message);
            e.details["field_path"] = format!("{path}.{key}").into();
            e.details["phase"] = "route".into();
            e
        };
        if self.avoid_labels == LabelAvoidance::None {
            if self.label_policy.is_some() {
                return Err(error(
                    "label_policy",
                    "Select estimated or measured labels first.",
                ));
            }
            if self.forbid_unrelated_label_hits {
                return Err(error(
                    "forbid_unrelated_label_hits",
                    "Select estimated or measured labels first.",
                ));
            }
        }
        if let Some(index) = self.keepouts.iter().position(|rect| !valid_keepout(rect)) {
            return Err(error(
                &format!("keepouts[{index}]"),
                "Use ordered rectangles within coordinate limits.",
            ));
        }
        if (self.zero_tunnel || self.preset == RoutingPreset::ZeroTunnel)
            && self.tunnel_policy != TunnelPolicy::Never
        {
            return Err(error(
                "tunnel_policy",
                "Zero tunnel routing requires tunnel_policy never.",
            ));
        }
        let cost = matches!(
            self.tunnel_policy,
            TunnelPolicy::Congested | TunnelPolicy::Auto
        );
        for (key, unused) in [
            ("max_wire_span", !cost && self.max_wire_span.is_some()),
            (
                "max_crossings",
                !cost && self.quality.legacy() && self.max_crossings.is_some(),
            ),
            (
                "max_fanout_direct",
                !cost
                    && self.tunnel_policy != TunnelPolicy::GlobalOnly
                    && self.max_fanout_direct.is_some(),
            ),
        ] {
            if unused {
                return Err(error(
                    key,
                    "This soft threshold has no effect under the selected policy.",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoutingPolicy {
    #[serde(
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub label_policy: Option<LabelPolicy>,
    #[serde(skip_serializing_if = "RouteQuality::legacy")]
    pub quality: RouteQuality,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub forbid_unrelated_label_hits: bool,
    #[serde(skip_serializing_if = "LabelAvoidance::disabled")]
    pub avoid_labels: LabelAvoidance,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keepouts: Vec<KeepoutRect>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub forbid_dangling: bool,
    pub zero_tunnel: bool,
    pub tunnel_policy: TunnelPolicy,
    pub preset: RoutingPreset,
    #[serde(
        deserialize_with = "max_wire_span",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_wire_span: Option<u32>,
    #[serde(
        deserialize_with = "max_crossings",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_crossings: Option<u32>,
    #[serde(
        deserialize_with = "max_fanout_direct",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_fanout_direct: Option<u32>,
    #[serde(deserialize_with = "congestion_passes")]
    pub congestion_passes: u8,
}

impl LabelAvoidance {
    fn disabled(&self) -> bool {
        *self == Self::None
    }
}

impl Default for RoutingPolicy {
    fn default() -> Self {
        Self {
            label_policy: None,
            quality: RouteQuality::Legacy,
            forbid_unrelated_label_hits: false,
            avoid_labels: LabelAvoidance::None,
            keepouts: vec![],
            forbid_dangling: false,
            zero_tunnel: false,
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
    #[serde(
        deserialize_with = "max_components_per_sheet",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_components_per_sheet: Option<u32>,
    #[serde(
        deserialize_with = "max_external_ports",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_external_ports: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuthoringPolicy {
    pub routing: RoutingPolicy,
    pub subcircuits: SubcircuitPolicy,
}

/// Absolute physical-net caps, checked on the final normalized candidate.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HardLimits {
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_wire_span: Option<u32>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_crossings: Option<u32>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_fanout_direct: Option<u32>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    pub max_wire_length: Option<u32>,
}
// Keep the bounds in one place for script-supplied policy fields.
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
            let value = u32::deserialize(d);
            match value {
                Ok(n) if (min..=max).contains(&n) => Ok(Some(n)),
                _ => Err(de::Error::custom(format!(
                    "{} must be an integer from {min} to {max}",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_bounds() {
        use serde_json::json;
        let policy = AuthoringPolicy::from_json(json!({})).unwrap();
        assert_eq!(policy.routing.tunnel_policy, TunnelPolicy::Never);
        assert_eq!(policy.routing.preset, RoutingPreset::Balanced);
        assert_eq!(policy.routing.congestion_passes, 4);
        assert!(!policy.subcircuits.auto_subcircuits);
        for (section, name, (min, max)) in [
            ("routing", "max_wire_span", SPAN),
            ("routing", "max_crossings", CROSSINGS),
            ("routing", "max_fanout_direct", FANOUT),
            ("routing", "congestion_passes", PASSES),
            ("subcircuits", "max_components_per_sheet", COMPONENTS),
            ("subcircuits", "max_external_ports", PORTS),
        ] {
            let (min, max) = (i64::from(min), i64::from(max));
            for n in [min - 1, min, max, max + 1] {
                let parsed = AuthoringPolicy::from_json(json!({section:{name:n}}));
                assert_eq!(parsed.is_ok(), (min..=max).contains(&n), "{name}={n}");
                if let Err(e) = parsed {
                    assert_eq!(e.code, "invalid_arguments");
                    assert!(e.message.contains(name));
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
