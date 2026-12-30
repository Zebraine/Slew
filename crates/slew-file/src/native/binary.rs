//! Candidate wire representations for version one. The plugin ABI's JSON tag
//! is local to that ABI. A binary file uses ordinary externally tagged enums.

use super::*;
use serde::{Deserializer, Serializer};
use slew_core::plugin::api;

// Keep the packed v1 I/O map unchanged. Only extended displays emit
// the two trailing fields. The positional study uses the ordinary Io type.
pub(super) mod io_field {
    use super::*;
    use slew_core::{Io, MatrixInput};

    macro_rules! io_fields {
        ($($field:ident: $ty:ty),+ $(,)?) => {
            #[derive(Serialize, Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Record {
                $($field: $ty,)+
                #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
                hex_digits: Option<u8>,
                #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
                hex_show_dp: Option<bool>,
            }

            impl From<Io> for Record {
                fn from(io: Io) -> Self {
                    let extended = io.hex_digits != 1 || !io.hex_show_dp;
                    Self {
                        $($field: io.$field,)+
                        hex_digits: extended.then_some(io.hex_digits),
                        hex_show_dp: extended.then_some(io.hex_show_dp),
                    }
                }
            }
            impl From<Record> for Io {
                fn from(r: Record) -> Self {
                    let hex_digits = r.hex_digits.unwrap_or(1);
                    Self {
                        $($field: r.$field,)+
                        hex_digits,
                        hex_show_dp: r.hex_show_dp.unwrap_or(hex_digits == 1),
                    }
                }
            }
        }
    }
    io_fields! {
        on_color: [u8;4], off_color: [u8;4], background: [u8;4], active_high: bool,
        switch_count: u8, slider_reverse: bool, slider_value: u32, rgb_multibit: bool,
        matrix_columns: u8, matrix_rows: u8, matrix_input: MatrixInput,
        matrix_circular: bool, matrix_persistence: u32,
    }

    pub(in crate::native) fn serialize<S: Serializer>(
        io: &Option<Io>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        io.map(Record::from).serialize(serializer)
    }
    pub(in crate::native) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Option<Io>, D::Error> {
        Ok(Option::<Record>::deserialize(deserializer)?.map(Io::from))
    }
}

macro_rules! wire_enum {
    ($name:ident { $($variant:ident $( { $($field:ident: $ty:ty),+ } )?),+ }) => {
        #[derive(Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        enum $name { $($variant $( { $($field: $ty),+ } )?),+ }
        impl From<api::$name> for $name {
            fn from(value: api::$name) -> Self {
                match value { $(api::$name::$variant $( { $($field),+ } )? =>
                    Self::$variant $( { $($field),+ } )?),+ }
            }
        }
        impl From<$name> for api::$name {
            fn from(value: $name) -> Self {
                match value { $($name::$variant $( { $($field),+ } )? =>
                    Self::$variant $( { $($field),+ } )?),+ }
            }
        }
    }
}

wire_enum!(Shape {
    Rect { min: [i32; 2], max: [i32; 2], fill: [u8; 4], stroke: [u8; 4] },
    Line { a: [i32; 2], b: [i32; 2], color: [u8; 4] },
    Ellipse { min: [i32; 2], max: [i32; 2], fill: [u8; 4], stroke: [u8; 4] },
    Text { at: [i32; 2], text: String, size: u8, color: [u8; 4] }
});
wire_enum!(PropertyKind { Boolean, Integer { min: i64, max: i64 }, Choice { values: Vec<String> } });

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PluginV1 {
    plugin: String,
    version: String,
    tool: String,
    name: String,
    bounds: [[i32; 2]; 2],
    ports: Vec<api::Port>,
    graphics: Vec<Shape>,
    properties: Vec<(String, String, String, PropertyKind)>,
    actions: Vec<api::Action>,
    values: api::Properties,
}

impl From<api::Component> for PluginV1 {
    fn from(c: api::Component) -> Self {
        let t = c.tool;
        Self {
            plugin: c.plugin,
            version: c.version,
            tool: t.id,
            name: t.name,
            bounds: t.bounds,
            ports: t.ports,
            graphics: t.graphics.into_iter().map(Into::into).collect(),
            properties: t
                .properties
                .into_iter()
                .map(|p| (p.id, p.label, p.default, p.kind.into()))
                .collect(),
            actions: t.actions,
            values: c.properties,
        }
    }
}
impl From<PluginV1> for api::Component {
    fn from(p: PluginV1) -> Self {
        Self {
            plugin: p.plugin,
            version: p.version,
            properties: p.values,
            tool: api::Tool {
                id: p.tool,
                name: p.name,
                bounds: p.bounds,
                ports: p.ports,
                graphics: p.graphics.into_iter().map(Into::into).collect(),
                properties: p
                    .properties
                    .into_iter()
                    .map(|(id, label, default, kind)| api::Property {
                        id,
                        label,
                        default,
                        kind: kind.into(),
                    })
                    .collect(),
                actions: p.actions,
            },
        }
    }
}

pub(super) mod plugin_field {
    use super::*;
    pub(in crate::native) fn serialize<S: Serializer>(
        v: &Option<api::Component>,
        s: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            v.serialize(s)
        } else {
            v.clone().map(PluginV1::from).serialize(s)
        }
    }
    pub(in crate::native) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<Option<api::Component>, D::Error> {
        if d.is_human_readable() {
            Option::deserialize(d)
        } else {
            Ok(Option::<PluginV1>::deserialize(d)?.map(Into::into))
        }
    }
}
