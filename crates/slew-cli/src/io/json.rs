//! Decode transport objects without losing a conflicting argument to last-key-wins parsing.
use serde::{
    Deserializer,
    de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};
use std::fmt::{self, Write};

pub(super) fn decode(bytes: &[u8], path: &mut String) -> serde_json::Result<Value> {
    let mut parser = serde_json::Deserializer::from_slice(bytes);
    let value = Json(path).deserialize(&mut parser)?;
    parser.end()?;
    Ok(value)
}

// Use one reusable path buffer. On failure the innermost visitor leaves
// the offending field in place, including indices in the original request.
struct Json<'a>(&'a mut String);
impl<'de> DeserializeSeed<'de> for Json<'_> {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Json<'_> {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value with unique object keys")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let start = self.0.len();
            if start > 0 {
                self.0.push('.');
            }
            self.0.push_str(&key);
            if object.contains_key(&key) {
                return Err(de::Error::custom(format!("Duplicate JSON field: {key}")));
            }
            object.insert(key, map.next_value_seed(Json(self.0))?);
            self.0.truncate(start);
        }
        Ok(Value::Object(object))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut values = Vec::new();
        let start = self.0.len();
        loop {
            write!(self.0, "[{}]", values.len()).expect("string buffer");
            let next = seq.next_element_seed(Json(self.0))?;
            self.0.truncate(start);
            let Some(value) = next else { break };
            values.push(value);
        }
        Ok(Value::Array(values))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(v.into())
    }
}
