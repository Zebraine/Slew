//! Borrowed, definite-length decoding for preflighted native payloads.
use super::{CodecError as Error, CodecResult as Result, Input, invalid, limits};
use serde::de::{self, DeserializeSeed, Deserializer, Visitor};
use std::fmt;

impl de::Error for Error {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Box::new(crate::Error(msg.to_string()))
    }
}

impl<'de> Input<'de> {
    fn text(&mut self, len: u64) -> Result<&'de str> {
        std::str::from_utf8(self.string(len)?).map_err(|_| invalid("Invalid CBOR UTF-8"))
    }

    fn items(&mut self, n: u64) -> Result<Items<'_, 'de>> {
        if n > limits::MAX_ENTRIES as u64 {
            return Err(invalid("CBOR container length limit exceeded"));
        }
        Ok(Items {
            input: self,
            remaining: n as usize,
        })
    }
}

impl<'de> Deserializer<'de> for &mut Input<'de> {
    type Error = Error;

    fn is_human_readable(&self) -> bool {
        false
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.head()? {
            (0, n) => visitor.visit_u64(n),
            (1, n) if n <= i64::MAX as u64 => visitor.visit_i64(!(n as i64)),
            (1, _) => Err(invalid("CBOR integer out of range")),
            (3, n) => visitor.visit_borrowed_str(self.text(n)?),
            (4, n) => self.items(n)?.sequence(visitor),
            (5, n) => self.items(n)?.map(visitor),
            (7, 20) => visitor.visit_bool(false),
            (7, 21) => visitor.visit_bool(true),
            (7, 22) => visitor.visit_unit(),
            _ => Err(invalid("Unsupported CBOR type in native document")),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 f32 f64 char str string byte_buf
        unit unit_struct ignored_any
    }

    // Only the bundle preflight permits CBOR byte strings.
    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let (2, len) = self.head()? else {
            return Err(invalid("Expected CBOR byte string"));
        };
        visitor.visit_borrowed_bytes(self.slice(len)?)
    }

    fn deserialize_u8<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_u64(visitor)
    }
    fn deserialize_u16<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_u64(visitor)
    }
    #[inline]
    fn deserialize_u32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        self.deserialize_u64(visitor)
    }
    #[inline]
    fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let (0, n) = self.head()? else {
            return Err(invalid("Expected unsigned CBOR integer"));
        };
        visitor.visit_u64(n)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let (4, n) = self.head()? else {
            return Err(invalid("Expected CBOR array"));
        };
        self.items(n)?.sequence(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        if let Some(rest) = self.bytes.strip_prefix(&[0xf6]) {
            self.bytes = rest;
            visitor.visit_none()
        } else {
            visitor.visit_some(self)
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
        if self.head()? != (4, len as u64) {
            return Err(invalid("Expected CBOR array of matching length"));
        }
        self.items(len as u64)?.sequence(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value> {
        self.deserialize_tuple(len, visitor)
    }

    // V1 structs always have field keys. Avoid instantiating a positional
    // deserializer as well for every derived document type.
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        self.deserialize_map(visitor)
    }
    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        let (5, n) = self.head()? else {
            return Err(invalid("Expected CBOR map"));
        };
        self.items(n)?.map(visitor)
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value> {
        match self.head()? {
            (0, n) => visitor.visit_u64(n),
            (3, n) => visitor.visit_borrowed_str(self.text(n)?),
            _ => Err(invalid("Expected CBOR field or variant key")),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        let tagged = match self.bytes.first().map(|b| b >> 5) {
            Some(0 | 3) => false,
            Some(5) if self.head()?.1 == 1 => true,
            _ => {
                return Err(invalid("Expected CBOR variant key or single-entry map"));
            }
        };
        visitor.visit_enum(Enum {
            input: self,
            tagged,
        })
    }
}

struct Items<'a, 'de> {
    input: &'a mut Input<'de>,
    remaining: usize,
}

impl<'de> Items<'_, 'de> {
    fn sequence<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value> {
        let result = visitor.visit_seq(&mut self)?;
        self.end()?;
        Ok(result)
    }
    fn map<V: Visitor<'de>>(mut self, visitor: V) -> Result<V::Value> {
        let result = visitor.visit_map(&mut self)?;
        self.end()?;
        Ok(result)
    }
    fn end(self) -> Result<()> {
        if self.remaining != 0 {
            return Err(invalid("Unconsumed CBOR container entries"));
        }
        Ok(())
    }
}

impl<'de> de::SeqAccess<'de> for Items<'_, 'de> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>> {
        if self.remaining == 0 {
            return Ok(None);
        }
        self.remaining -= 1;
        seed.deserialize(&mut *self.input).map(Some)
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.remaining)
    }
}

impl<'de> de::MapAccess<'de> for Items<'_, 'de> {
    type Error = Error;

    fn next_key_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>> {
        de::SeqAccess::next_element_seed(self, seed)
    }
    fn next_value_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<T::Value> {
        seed.deserialize(&mut *self.input)
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.remaining)
    }
}

struct Enum<'a, 'de> {
    input: &'a mut Input<'de>,
    tagged: bool,
}

impl<'de> de::EnumAccess<'de> for Enum<'_, 'de> {
    type Error = Error;
    type Variant = Self;

    fn variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<(T::Value, Self)> {
        let key = seed.deserialize(&mut *self.input)?;
        Ok((key, self))
    }
}

impl<'a, 'de> Enum<'a, 'de> {
    fn payload(self) -> Result<&'a mut Input<'de>> {
        if !self.tagged {
            return Err(invalid("Missing CBOR variant payload"));
        }
        Ok(self.input)
    }
}

impl<'de> de::VariantAccess<'de> for Enum<'_, 'de> {
    type Error = Error;

    fn unit_variant(self) -> Result<()> {
        if self.tagged {
            return de::Deserialize::deserialize(self.input);
        }
        Ok(())
    }
    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value> {
        seed.deserialize(self.payload()?)
    }
    fn tuple_variant<V: Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value> {
        self.payload()?.deserialize_tuple(len, visitor)
    }
    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value> {
        self.payload()?.deserialize_struct("", fields, visitor)
    }
}
