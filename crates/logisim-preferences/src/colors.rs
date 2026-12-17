//! Portable, sparse per-mode color choices. The editor owns all derived colors.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorScheme {
    #[default]
    Default,
    Ayu,
    Gruvbox,
    Nord,
    Catppuccin,
    Solarized,
}
impl ColorScheme {
    pub(crate) fn from_name<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // JSON objects such as {"nord":null} are not scheme names.
        Self::deserialize(serde::de::value::StringDeserializer::new(
            String::deserialize(d)?,
        ))
    }

    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::Ayu,
        Self::Gruvbox,
        Self::Nord,
        Self::Catppuccin,
        Self::Solarized,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Ayu => "Ayu",
            Self::Gruvbox => "Gruvbox",
            Self::Nord => "Nord",
            Self::Catppuccin => "Catppuccin",
            Self::Solarized => "Solarized",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CustomThemeColors {
    #[serde(deserialize_with = "object")]
    pub light: ThemeColorOverrides,
    #[serde(deserialize_with = "object")]
    pub dark: ThemeColorOverrides,
}

// Serde also accepts positional arrays for derived structs. Color maps are
// keyed by name only, so a new slot can never change the meaning of a file.
pub(crate) fn object<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Object<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
        type Value = T;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a color map")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Object(std::marker::PhantomData))
}

// Keep the JSON field names, Agent catalogue and editable slots in sync.
macro_rules! slots {
    ($($variant:ident => $field:ident),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum ColorSlot { $($variant),+ }
        impl ColorSlot {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
            pub const fn key(self) -> &'static str {
                match self { $(Self::$variant => stringify!($field)),+ }
            }
        }

        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(default, deny_unknown_fields)]
        pub struct ThemeColorOverrides {
            $(#[serde(with = "hex", skip_serializing_if = "Option::is_none")]
            pub $field: Option<[u8; 3]>),+
        }
        impl ThemeColorOverrides {
            pub fn get(&self, slot: ColorSlot) -> Option<[u8; 3]> {
                match slot { $(ColorSlot::$variant => self.$field),+ }
            }
            pub fn set(&mut self, slot: ColorSlot, value: Option<[u8; 3]>) {
                match slot { $(ColorSlot::$variant => self.$field = value),+ }
            }
        }
    };
}
slots! {
    Canvas => canvas, Grid => grid, Surface => surface, Chrome => chrome,
    Panel => panel, Border => border, Text => text, Accent => accent,
    SignalLow => signal_low, SignalHigh => signal_high, SignalBus => signal_bus,
    SignalUnknown => signal_unknown, SignalError => signal_error, SignalMismatch => signal_mismatch,
}

mod hex {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(v: &Option<[u8; 3]>, s: S) -> Result<S::Ok, S::Error> {
        let [r, g, b] = v.expect("empty slots skipped");
        s.serialize_str(&format!("#{r:02X}{g:02X}{b:02X}"))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 3]>, D::Error> {
        let text = String::deserialize(d)?;
        let digits = text
            .strip_prefix('#')
            .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| D::Error::custom("expected #RRGGBB"))?;
        let [_, r, g, b] = u32::from_str_radix(digits, 16)
            .map_err(D::Error::custom)?
            .to_be_bytes();
        Ok(Some([r, g, b]))
    }
}
